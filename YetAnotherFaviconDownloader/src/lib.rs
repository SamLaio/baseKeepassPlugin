use basekeepass::{
    EntryTimes, Plugin, PluginDescriptor, Record, SelectedEntry, SelectionKind,
    egui::{ColorImage, TextureHandle, Ui},
};
use image::{ImageFormat, ImageReader, Limits};
use reqwest::Url;
use std::{
    io::Cursor,
    net::{Ipv4Addr, SocketAddr},
};

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "YetAnotherFaviconDownloader",
    start: || Ok(Box::new(Preview::default())),
};
const INVALID: &str = "無法讀取圖示，僅接受最大 512 × 512 的 PNG 或 ICO。";
const NO_HOST: &str = "無法確認網站的公開 IPv4 位址。";

use std::time::Duration;
use tokio::{
    runtime::{Builder, Runtime},
    sync::oneshot,
};

struct Job<T> {
    runtime: Option<Runtime>,
    reply: oneshot::Receiver<Result<T, &'static str>>,
}
impl<T: Send + 'static> Job<T> {
    fn start(
        work: impl Future<Output = Result<T, &'static str>> + Send + 'static,
    ) -> Result<Self, &'static str> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|_| "無法啟動背景查詢。")?;
        let (tx, reply) = oneshot::channel();
        runtime.spawn(async move {
            let result = tokio::time::timeout(Duration::from_secs(12), work)
                .await
                .unwrap_or(Err("查詢逾時。"));
            let _ = tx.send(result);
        });
        Ok(Self {
            runtime: Some(runtime),
            reply,
        })
    }
    fn result(&mut self) -> Option<Result<T, &'static str>> {
        match self.reply.try_recv() {
            Ok(value) => Some(value),
            Err(oneshot::error::TryRecvError::Closed) => Some(Err("查詢中斷。")),
            Err(oneshot::error::TryRecvError::Empty) => None,
        }
    }
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}
async fn limited(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, &'static str> {
    if response.status() != reqwest::StatusCode::OK {
        return Err("伺服器未提供資料。");
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "回應中斷。")? {
        if chunk.len() > max - data.len() {
            return Err("回應超過大小限制。");
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn favicon(raw: &str) -> Option<Url> {
    if !raw.get(..8)?.eq_ignore_ascii_case("https://")
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let authority = raw[8..].split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.ends_with(':') {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let host = url.domain()?;
    if url.port().is_some()
        || !host.contains('.')
        || host.len() > 253
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || matches!(
            host.rsplit('.').next()?,
            "localhost"
                | "local"
                | "internal"
                | "lan"
                | "home"
                | "arpa"
                | "onion"
                | "test"
                | "invalid"
                | "example"
        )
    {
        return None;
    }
    Url::parse(&format!("https://{host}/favicon.ico")).ok()
}

fn public(ip: Ipv4Addr) -> bool {
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !matches!(
            ip.octets(),
            [0 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [192, 0, 0, _]
                | [192, 88, 99, _]
                | [198, 18..=19, ..]
        )
}

fn decode(data: &[u8]) -> Result<image::RgbaImage, &'static str> {
    let format = image::guess_format(data).map_err(|_| INVALID)?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Ico) {
        return Err(INVALID);
    }
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let pixels = reader.decode().map_err(|_| INVALID)?.into_rgba8();
    Ok(pixels)
}

fn save(path: &std::path::Path, pixels: &image::RgbaImage) -> Result<(), &'static str> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("請使用 .png 副檔名。");
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("路徑錯誤。")?)
        .map_err(|_| "無法建立暫存檔。")?;
    pixels
        .write_to(&mut file, ImageFormat::Png)
        .map_err(|_| "無法寫入 PNG。")?;
    file.persist_noclobber(path)
        .map_err(|_| "無法儲存。請使用未存在的新檔名。")?;
    Ok(())
}
async fn download(url: Url) -> Result<image::RgbaImage, &'static str> {
    let host = url.domain().ok_or(NO_HOST)?;
    let mut selected = None;
    for addr in tokio::net::lookup_host((host, 443))
        .await
        .map_err(|_| NO_HOST)?
    {
        if let SocketAddr::V4(v4) = addr {
            if !public(*v4.ip()) {
                return Err(NO_HOST);
            }
            selected = Some(addr);
        }
    }
    // 固定已驗證的目的位址，避免連線時重新解析網域。
    let addr = selected.ok_or(NO_HOST)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .resolve(host, addr)
        .build()
        .map_err(|_| NO_HOST)?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "無法連線至網站。")?;
    decode(&limited(response, 512 * 1024).await?)
}

#[derive(Default)]
struct Preview {
    provider: Provider,
    size: Option<u32>,
    from_title: bool,
    target: Option<Url>,
    job: Option<Job<image::RgbaImage>>,
    texture: Option<(TextureHandle, image::RgbaImage)>,
    message: Option<&'static str>,
    batch: Batch,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Provider {
    #[default]
    Origin,
    Duck,
    Google,
    Yandex,
}

impl Provider {
    fn endpoint(self, source: &Url, size: u32) -> Result<Url, &'static str> {
        // 一律從經檢查的原站網址取網域，絕不帶原始路徑、帳號或查詢字串。
        let host = source.domain().ok_or(NO_HOST)?;
        let target = match self {
            Self::Origin => return Ok(source.clone()),
            Self::Duck => format!("https://icons.duckduckgo.com/ip3/{host}.ico"),
            Self::Google => format!(
                "https://t0.gstatic.com/faviconV2?client=SOCIAL&type=FAVICON&fallback_opts=TYPE,SIZE,URL&url=https://{host}&size={size}"
            ),
            Self::Yandex => format!("https://favicon.yandex.net/favicon/{host}"),
        };
        Url::parse(&target).map_err(|_| NO_HOST)
    }

    fn controls(&mut self, ui: &mut Ui, max: &mut u32) -> bool {
        let previous = (*self, *max);
        ui.horizontal_wrapped(|ui| {
            ui.label("圖示來源");
            for (source, name) in [
                (Self::Origin, "原網站"),
                (Self::Duck, "DuckDuckGo"),
                (Self::Google, "Google"),
                (Self::Yandex, "Yandex"),
            ] {
                ui.selectable_value(self, source, name);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("最大邊長");
            for size in [16, 32, 48, 64, 128, 256, 512] {
                ui.selectable_value(max, size, size.to_string());
            }
        });
        if *self != Self::Origin {
            ui.label("以下第三方會收到網站網域及你的 IP。請先核對目的位址，勿送出內部網站。");
        }
        previous != (*self, *max)
    }
}

async fn fetch_icon(
    source: Url,
    provider: Provider,
    max: u32,
) -> Result<image::RgbaImage, &'static str> {
    download(provider.endpoint(&source, max)?)
        .await
        .map(|image| resize(image, max))
}

struct Icon {
    texture: TextureHandle,
    image: image::RgbaImage,
    png: Vec<u8>,
    enabled: bool,
}

#[derive(Default)]
struct Batch {
    from_title: bool,
    targets: Vec<Url>,
    results: Vec<Result<Icon, &'static str>>,
    proposal: Option<Vec<Option<Vec<u8>>>>,
    size: Option<u32>,
    running: bool,
}

fn resize(image: image::RgbaImage, max: u32) -> image::RgbaImage {
    if image.width().max(image.height()) <= max {
        return image;
    }
    image::DynamicImage::ImageRgba8(image)
        .thumbnail(max, max)
        .into_rgba8()
}
fn icon_preview(ui: &Ui, image: image::RgbaImage, max: u32) -> Result<Icon, &'static str> {
    let image = resize(image, max);
    let mut png = Cursor::new(Vec::new());
    image
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|_| INVALID)?;
    if png.get_ref().len() > 512 * 1024 {
        return Err(INVALID);
    }
    let preview = ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    Ok(Icon {
        image,
        png: png.into_inner(),
        texture: ui
            .ctx()
            .load_texture("favicon-group", preview, Default::default()),
        enabled: true,
    })
}

fn icon_source(record: &Record, from_title: bool) -> Option<Url> {
    if !from_title || !record.url.trim().is_empty() {
        return favicon(&record.url);
    }
    let title = record.title.trim();
    if title.is_empty() || title.contains(['/', ':', '@', '?', '#', '%', '\\']) || !title.is_ascii()
    {
        return None;
    }
    favicon(&format!("https://{title}"))
}

fn domains(rows: &[SelectedEntry], from_title: bool) -> Vec<Url> {
    let mut urls = Vec::new();
    for row in rows {
        if let Some(url) = icon_source(&row.record, from_title)
            && !urls.contains(&url)
        {
            urls.push(url);
            if urls.len() > 32 {
                break;
            }
        }
    }
    urls
}

impl Batch {
    fn proposal(&self, rows: &[SelectedEntry]) -> Result<Vec<Option<Vec<u8>>>, &'static str> {
        let mut total = 0;
        let mut output = Vec::with_capacity(rows.len());
        for row in rows {
            let png = icon_source(&row.record, self.from_title)
                .and_then(|url| self.targets.iter().position(|target| target == &url))
                .and_then(|index| self.results.get(index))
                .and_then(|r| r.as_ref().ok())
                .filter(|icon| icon.enabled)
                .map(|icon| &icon.png);
            total += png.map_or(0, Vec::len);
            if total > 8 * 1024 * 1024 {
                return Err("合計超過 8 MiB，請縮小尺寸或減少選取項目。");
            }
            output.push(png.cloned());
        }
        if total == 0 {
            return Err("請先選擇已成功下載的圖示。");
        }
        Ok(output)
    }
}
impl Plugin for Preview {
    fn selection_kind(&self) -> Option<SelectionKind> {
        Some(SelectionKind::Urls)
    }
    fn take_icons(&mut self) -> Option<Vec<Option<Vec<u8>>>> {
        self.batch.proposal.take()
    }
    fn selection_ui(&mut self, ui: &mut Ui, rows: &[SelectedEntry]) -> Option<Vec<EntryTimes>> {
        let mut from_title = self.batch.from_title;
        ui.checkbox(
            &mut from_title,
            "網址空白時，將僅有網域名稱的標題作為連線目標",
        );
        let urls = domains(rows, from_title);
        if self.batch.targets != urls || from_title != self.batch.from_title {
            *self = Self::default();
            self.batch.from_title = from_title;
            self.batch.targets = urls;
        }
        if ui
            .button("將全部選取項目的自訂圖示重設為預設圖示…")
            .clicked()
        {
            self.job = None;
            self.batch.running = false;
            self.batch.proposal = Some(vec![Some(vec![]); rows.len()]);
            return None;
        }
        if self.batch.targets.is_empty() || self.batch.targets.len() > 32 {
            ui.label("一次請選取 1 至 32 個不同的公開 HTTPS 網域。");
            return None;
        }
        let mut max = self.batch.size.unwrap_or(128);
        if !self.batch.running && self.provider.controls(ui, &mut max) {
            self.batch.size = Some(max);
            self.batch.results.clear();
            self.message = None;
        }
        if let Some(result) = self.job.as_mut().and_then(Job::result) {
            self.job = None;
            self.batch
                .results
                .push(result.and_then(|image| icon_preview(ui, image, max)));
        }
        ui.label("每個網域要求一次圖示，目的網站會收到你的 IP。無效網址及下載失敗的項目會略過。");
        if self.batch.running {
            if self.job.is_none() {
                if let Some(url) = self.batch.targets.get(self.batch.results.len()) {
                    match Job::start(fetch_icon(url.clone(), self.provider, max)) {
                        Ok(job) => self.job = Some(job),
                        Err(err) => self.batch.results.push(Err(err)),
                    }
                } else {
                    self.batch.running = false;
                }
            }
            if ui.button("取消剩餘下載").clicked() {
                self.job = None;
                self.batch.running = false;
            }
        } else {
            if ui.button("確認連線並逐一預覽").clicked() {
                self.batch.running = true;
                self.batch.results.clear();
                self.message = None;
            }
            if !self.batch.results.is_empty() && ui.button("套用勾選的圖示…").clicked() {
                match self.batch.proposal(rows) {
                    Ok(png) => self.batch.proposal = Some(png),
                    Err(message) => self.message = Some(message),
                }
            }
        }
        basekeepass::egui::ScrollArea::vertical()
            .id_salt("icons")
            .max_height(basekeepass::list_height(
                ui,
                usize::from(self.message.is_some()),
            ))
            .show(ui, |ui| {
                for (i, url) in self.batch.targets.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        if let Ok(endpoint) = self.provider.endpoint(url, max) {
                            ui.label(endpoint.as_str());
                        }
                        match self.batch.results.get_mut(i) {
                            Some(Ok(icon)) => {
                                ui.image((icon.texture.id(), basekeepass::egui::vec2(32., 32.)));
                                ui.checkbox(&mut icon.enabled, "套用");
                                if ui.button("另存 PNG").clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter("PNG", &["png"])
                                        .set_file_name("favicon.png")
                                        .save_file()
                                {
                                    self.message = Some(
                                        save(&path, &icon.image).err().unwrap_or("已儲存 PNG。"),
                                    );
                                }
                            }
                            Some(Err(err)) => {
                                ui.label(*err);
                            }
                            None => {}
                        }
                    });
                }
            });
        if let Some(message) = self.message {
            ui.label(message);
        }
        None
    }
    fn status(&self) -> &str {
        "下載並預覽網站圖示"
    }
    fn uses_draft(&self) -> bool {
        true
    }
    fn ui(&mut self, ui: &mut Ui, draft: Option<&mut Record>) -> bool {
        let mut from_title = self.from_title;
        if draft.as_ref().is_some_and(|r| r.url.trim().is_empty()) {
            ui.checkbox(&mut from_title, "使用僅有網域名稱的標題作為連線目標");
        } else {
            from_title = false;
        }
        let target = draft.and_then(|r| icon_source(r, from_title));
        if self.target != target || self.from_title != from_title {
            *self = Self {
                from_title,
                target,
                ..Default::default()
            };
        }
        let Some(url) = &self.target else {
            ui.label("請分享一筆含公開 HTTPS 網域的項目。");
            return false;
        };
        let mut max = self.size.unwrap_or(128);
        if self.job.is_none() && self.provider.controls(ui, &mut max) {
            self.size = Some(max);
            self.texture = None;
            self.message = None;
        }
        let Ok(endpoint) = self.provider.endpoint(url, max) else {
            return false;
        };
        if let Some(result) = self.job.as_mut().and_then(Job::result) {
            self.job = None;
            match result {
                Ok(image) => {
                    let preview = ColorImage::from_rgba_unmultiplied(
                        [image.width() as usize, image.height() as usize],
                        image.as_raw(),
                    );
                    self.texture = Some((
                        ui.ctx()
                            .load_texture("favicon", preview, Default::default()),
                        image,
                    ));
                }
                Err(e) => self.message = Some(e),
            }
        }
        ui.label(format!(
            "只向 {} 要求圖示。該網站可看到你的 IP。",
            endpoint.as_str()
        ));
        if self.job.is_some() {
            if ui.button("取消下載").clicked() {
                self.job = None;
            }
        } else if ui.button("同意連線並預覽圖示").clicked() {
            self.message = None;
            self.texture = None;
            match Job::start(fetch_icon(url.clone(), self.provider, max)) {
                Ok(job) => self.job = Some(job),
                Err(e) => self.message = Some(e),
            }
        }
        if let Some((t, pixels)) = &self.texture {
            ui.image((t.id(), basekeepass::egui::vec2(48., 48.)));
            if ui.button("另存 PNG").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG", &["png"])
                    .set_file_name("favicon.png")
                    .save_file()
            {
                self.message = Some(save(&path, pixels).err().unwrap_or("已儲存 PNG。"));
            }
        }
        if let Some(msg) = self.message {
            ui.label(msg);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_receives_only_domain_and_requested_size() {
        let source = favicon("https://keepass.info/a/path?secret=x#private").unwrap();
        for (provider, host) in [
            (Provider::Origin, "keepass.info"),
            (Provider::Duck, "icons.duckduckgo.com"),
            (Provider::Google, "t0.gstatic.com"),
            (Provider::Yandex, "favicon.yandex.net"),
        ] {
            let url = provider.endpoint(&source, 64).unwrap();
            assert_eq!(url.domain(), Some(host));
            assert!(url.as_str().contains("keepass.info"));
            for word in ["private", "secret", "/a/path"] {
                assert!(!url.as_str().contains(word));
            }
            let mut choice = provider;
            let mut max = 64;
            basekeepass::egui::__run_test_ui(|ui| assert!(!choice.controls(ui, &mut max)));
        }
        assert!(
            Provider::Google
                .endpoint(&source, 64)
                .unwrap()
                .as_str()
                .ends_with("size=64")
        );
        assert_eq!(
            resize(image::RgbaImage::new(256, 128), 32).dimensions(),
            (32, 16)
        );
    }

    #[test]
    #[ignore = "手動連線至四個公開圖示端點，僅傳送 keepass.info 網域"]
    fn public_icon_providers() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let source = favicon("https://keepass.info").unwrap();
        for provider in [
            Provider::Origin,
            Provider::Duck,
            Provider::Google,
            Provider::Yandex,
        ] {
            let url = provider.endpoint(&source, 64).unwrap();
            let image = runtime
                .block_on(fetch_icon(source.clone(), provider, 64))
                .unwrap();
            println!("{} {:?}", url.domain().unwrap(), image.dimensions());
            assert!(
                image.width() > 1
                    && image.width() <= 64
                    && image.height() > 1
                    && image.height() <= 64
            );
        }
    }
    #[test]
    fn title_targets_are_opt_in_and_limited_to_plain_domains() {
        let mut row = Record::default();
        for title in [
            "alice@foo.org",
            "foo.org/login",
            "foo.org:443",
            "foo.org?key",
            "127.0.0.1",
            "private.local",
            "foo.org login",
            "foo%2eorg",
        ] {
            row.title = title.to_owned();
            assert!(icon_source(&row, true).is_none());
        }
        row.title = "foo.org".into();
        assert!(icon_source(&row, false).is_none());
        assert_eq!(
            icon_source(&row, true).unwrap().as_str(),
            "https://foo.org/favicon.ico"
        );
        row.url = "https://bar.org/path".into();
        assert_eq!(
            icon_source(&row, true).unwrap().as_str(),
            "https://bar.org/favicon.ico"
        );
        row.url = "http://untrusted.org".into();
        assert!(icon_source(&row, true).is_none());
    }
    #[test]
    fn batch_maps_results_to_the_original_rows_and_skips_unsafe_sites() {
        let rows: Vec<_> = [
            "https://foo.org/secret",
            "http://foo.org",
            "https://foo.org/login?x=1",
            "https://bar.org/",
        ]
        .into_iter()
        .map(|url| {
            let mut record = Record::default();
            record.url = url.into();
            SelectedEntry {
                record,
                times: None,
            }
        })
        .collect();
        let mut batch = Batch {
            targets: domains(&rows, false),
            ..Default::default()
        };
        assert_eq!(batch.targets.len(), 2);
        basekeepass::egui::__run_test_ui(|ui| {
            let mut preview = Preview::default();
            assert!(preview.selection_ui(ui, &rows).is_none());
            assert!(!preview.batch.running && preview.job.is_none());
            batch
                .results
                .push(icon_preview(ui, image::RgbaImage::new(256, 128), 128));
        });
        batch.results.push(Err(INVALID));
        let output = batch.proposal(&rows).unwrap();
        assert_eq!(output[0], output[2]);
        assert!(output[1].is_none() && output[3].is_none());
        assert_eq!(
            decode(output[0].as_ref().unwrap()).unwrap().dimensions(),
            (128, 64)
        );
        batch.results[0].as_mut().unwrap().enabled = false;
        assert!(batch.proposal(&rows).is_err());
    }
    #[test]
    fn host_lifecycle() {
        let mut plugin = (DESCRIPTOR.start)().unwrap();
        let mut record = Record::default();
        record.url = "https://example.org/login".into();
        record.password = "fixture-only".into();
        basekeepass::egui::__run_test_ui(|ui| {
            assert!(!plugin.ui(ui, None));
            assert!(!plugin.ui(ui, Some(&mut record)));
        });
        drop(plugin);
        assert!(record.password == "fixture-only");
    }
    #[test]
    fn private_hosts_rejected_and_path_discarded() {
        for raw in [
            "https://127.0.0.1/login",
            "https://[::1]",
            "http://example.org",
            "https://a.local",
            "https://example.org:8443",
            "https://user@example.org",
            "https:///example.org",
            "https://localhost",
            "https://127.1",
        ] {
            assert!(favicon(raw).is_none());
        }
        assert_eq!(
            favicon("https://example.org:443/account?t=private#k")
                .unwrap()
                .as_str(),
            "https://example.org/favicon.ico"
        );
        for ip in [
            "192.168.3.1",
            "100.64.0.2",
            "198.18.0.1",
            "169.254.169.254",
            "10.0.0.1",
            "127.0.0.1",
            "0.0.0.0",
            "192.0.2.1",
            "224.0.1.1",
        ] {
            assert!(!public(ip.parse().unwrap()));
        }
        assert!(public(Ipv4Addr::new(8, 8, 8, 8)));
    }
    #[test]
    fn reencodes_png_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("favicon.png");
        let pixels = image::RgbaImage::new(16, 16);
        save(&file, &pixels).unwrap();
        assert!(save(&file, &image::RgbaImage::new(2, 2)).is_err());
        assert_eq!(decode(&std::fs::read(&file).unwrap()).unwrap(), pixels);
        assert!(save(&dir.path().join("x.exe"), &pixels).is_err());
    }
    #[test]
    fn bounds_and_decodes_icon() {
        for dim in [16, 513] {
            let image = image::DynamicImage::new_rgba8(dim, 16);
            let mut encoded = Cursor::new(Vec::new());
            image.write_to(&mut encoded, ImageFormat::Png).unwrap();
            assert_eq!(decode(encoded.get_ref()).is_ok(), dim == 16);
        }
        assert!(decode(b"<html>").is_err());
    }
}
