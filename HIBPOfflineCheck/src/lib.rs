use basekeepass::{
    EntryTimes, Plugin, PluginDescriptor, Record, SelectedEntry, SelectionKind, egui::Ui,
};
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use zeroize::Zeroizing;

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "HIBPOfflineCheck",
    start: || Ok(Box::new(Checker::default())),
};

type Target = Option<[u8; 20]>;
type Targets = Zeroizing<Vec<Target>>;
#[derive(Debug, PartialEq, Clone, Copy)]
enum Finding {
    Skipped,
    Absent,
    Hits(u64),
    Possible,
}
type Outcome = Result<Vec<Finding>, &'static str>;
const INVALID: &str = "文字檔格式錯誤，請選擇 SHA-1:次數 的 HIBP 文字檔。";
const BAD_BLOOM: &str = "Bloom 檔案格式錯誤或版本不支援。";
const IO_ERROR: &str = "無法讀取本機檔案。";
const CANCEL: &str = "已取消。";

fn target(record: &Record) -> Target {
    (!record.password.is_empty()).then(|| Sha1::digest(record.password.as_bytes()).into())
}

fn scan(reader: impl BufRead, targets: &[Target], cancel: &AtomicBool) -> Outcome {
    let mut pending = HashMap::<&[u8; 20], Vec<usize>>::new();
    let mut results = vec![Finding::Skipped; targets.len()];
    for (i, hash) in targets.iter().enumerate() {
        if let Some(hash) = hash {
            pending.entry(hash).or_default().push(i);
            results[i] = Finding::Absent;
        }
    }
    each_hash(reader, cancel, |decoded, count| {
        if let Some(indices) = pending.remove(&decoded) {
            for i in indices {
                results[i] = if count == 0 {
                    Finding::Absent
                } else {
                    Finding::Hits(count)
                };
            }
        }
        Ok(!pending.is_empty())
    })?;
    Ok(results)
}

fn each_hash(
    mut reader: impl BufRead,
    cancel: &AtomicBool,
    mut visit: impl FnMut([u8; 20], u64) -> Result<bool, &'static str>,
) -> Result<(), &'static str> {
    let mut row = String::new();
    let mut seen = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCEL);
        }
        row.clear();
        let size = reader
            .by_ref()
            .take(80)
            .read_line(&mut row)
            .map_err(|_| IO_ERROR)?;
        if size == 0 {
            return if seen { Ok(()) } else { Err(INVALID) };
        }
        if size >= 80 {
            return Err(INVALID);
        }
        let (digest, count) = row
            .trim_end_matches(['\r', '\n'])
            .split_once(':')
            .ok_or(INVALID)?;
        let mut decoded = [0; 20];
        hex::decode_to_slice(digest, &mut decoded).map_err(|_| INVALID)?;
        if !count.bytes().all(|c| c.is_ascii_digit()) {
            return Err(INVALID);
        }
        let count = count.parse::<u64>().map_err(|_| INVALID)?;
        if !visit(decoded, count)? {
            return Ok(());
        }
        seen = true;
    }
}

// 對照 HIBPOfflineCheck BloomFilter.ComputeHash，輸入固定為 20 bytes 的 SHA-1。
// 原版只把 seed 放入第一個累加器，與常見的 MurmurHash3 x64 實作不同。
fn locations(digest: &[u8; 20], seed: u32) -> [u64; 2] {
    const A: u64 = 0x87c37b91114253d5;
    const B: u64 = 0x4cf5ad432745937f;
    let mix = |v: u64| v.wrapping_mul(A).rotate_left(31).wrapping_mul(B);
    let finish = |mut v: u64| {
        v = (v ^ (v >> 33)).wrapping_mul(0xff51afd7ed558ccd);
        v = (v ^ (v >> 33)).wrapping_mul(0xc4ceb9fe1a85ec53);
        v ^ (v >> 33)
    };
    let k1 = u64::from_le_bytes(digest[..8].try_into().unwrap());
    let k2 = u64::from_le_bytes(digest[8..16].try_into().unwrap());
    let tail = u32::from_le_bytes(digest[16..].try_into().unwrap());
    let mut a = (u64::from(seed) ^ mix(k1))
        .rotate_left(27)
        .wrapping_mul(5)
        .wrapping_add(0x52dce729);
    let mut b = k2
        .wrapping_mul(B)
        .rotate_left(33)
        .wrapping_mul(A)
        .rotate_left(31)
        .wrapping_add(a)
        .wrapping_mul(5)
        .wrapping_add(0x38495ab5);
    a ^= mix(u64::from(tail)) ^ 20;
    b ^= 20;
    a = a.wrapping_add(b);
    b = b.wrapping_add(a);
    a = finish(a).wrapping_add(finish(b));
    [a, finish(b).wrapping_add(a)]
}

const CHUNK: u64 = 64 * 1024 * 1024;
fn build_filter(
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<(), &'static str> {
    if !source.is_file()
        || !destination
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("bin"))
    {
        return Err("請選擇文字來源及新的 .bin 檔名。");
    }
    let file = File::open(source).map_err(|_| IO_ERROR)?;
    // 以最短合法行估計容量，避免大檔掃描兩遍。預估上限防止惡意稀疏檔耗盡記憶體。
    let bytes = file.metadata().map_err(|_| IO_ERROR)?.len();
    let capacity = bytes.div_ceil(43);
    if capacity == 0 || capacity > 1_500_000_000 {
        return Err("來源檔為空或超過建立上限。");
    }
    let rate = 0.001f32;
    let bits =
        (-(capacity as f64) * f64::from(rate).ln() / std::f64::consts::LN_2.powi(2)).ceil() as u64;
    let rounds = 10u32;
    let size = usize::try_from(bits.div_ceil(CHUNK) * (CHUNK / 8)).map_err(|_| IO_ERROR)?;
    let mut data = Vec::new();
    data.try_reserve_exact(size).map_err(|_| "記憶體不足。")?;
    data.resize(size, 0u8);
    let mut count = 0u64;
    each_hash(
        BufReader::with_capacity(256 * 1024, file),
        cancel,
        |hash, _| {
            count += 1;
            if count > capacity {
                return Err("來源檔已變更。");
            }
            for seed in 0..rounds / 2 {
                for value in locations(&hash, seed) {
                    let bit = value % bits;
                    data[(bit / 8) as usize] |= 1 << (bit % 8);
                }
            }
            Ok(true)
        },
    )?;
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCEL);
    }
    let mut out = File::create_new(destination).map_err(|_| "無法建立檔案，請勿覆寫現有檔案。")?;
    let result = (|| {
        out.write_all(&capacity.to_le_bytes())
            .map_err(|_| IO_ERROR)?;
        out.write_all(&rate.to_le_bytes()).map_err(|_| IO_ERROR)?;
        out.write_all(&bits.to_le_bytes()).map_err(|_| IO_ERROR)?;
        out.write_all(&rounds.to_le_bytes()).map_err(|_| IO_ERROR)?;
        out.write_all(&0u32.to_le_bytes()).map_err(|_| IO_ERROR)?;
        for chunk in data.chunks((CHUNK / 8) as usize) {
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCEL);
            }
            out.write_all(chunk).map_err(|_| IO_ERROR)?;
        }
        out.sync_all().map_err(|_| IO_ERROR)
    })();
    drop(out);
    if result.is_err() {
        let _ = std::fs::remove_file(destination);
    }
    result
}

// BitStorage 以 64 Mbit 一區塊寫入，末區塊仍會補齊。只讀取所需位元。
fn bloom(mut reader: impl Read + Seek, targets: &[Target], cancel: &AtomicBool) -> Outcome {
    let mut header = [0; 28];
    reader.read_exact(&mut header).map_err(|_| BAD_BLOOM)?;
    let capacity = i64::from_le_bytes(header[0..8].try_into().unwrap());
    let rate = f32::from_le_bytes(header[8..12].try_into().unwrap());
    let bits = u64::from_le_bytes(header[12..20].try_into().unwrap());
    let rounds = u32::from_le_bytes(header[20..24].try_into().unwrap());
    if capacity <= 0
        || !(rate > 0. && rate < 1.)
        || bits == 0
        || !(2..=128).contains(&rounds)
        || header[24..] != [0; 4]
        || reader.seek(SeekFrom::End(0)).map_err(|_| IO_ERROR)?
            != 28 + bits.div_ceil(CHUNK) * (CHUNK / 8)
    {
        return Err(BAD_BLOOM);
    }
    targets
        .iter()
        .map(|hash| {
            let Some(hash) = hash else {
                return Ok(Finding::Skipped);
            };
            for seed in 0..rounds / 2 {
                if cancel.load(Ordering::Relaxed) {
                    return Err(CANCEL);
                }
                for location in locations(hash, seed) {
                    let bit = location % bits;
                    let mut value = [0];
                    reader
                        .seek(SeekFrom::Start(28 + bit / 8))
                        .and_then(|_| reader.read_exact(&mut value))
                        .map_err(|_| IO_ERROR)?;
                    if value[0] & (1 << (bit % 8)) == 0 {
                        return Ok(Finding::Absent);
                    }
                }
            }
            Ok(Finding::Possible)
        })
        .collect()
}

#[derive(Default)]
struct Checker {
    excluded: Vec<bool>,
    hits_only: bool,
    labels: Labels,
    cancel: Arc<AtomicBool>,
    job: Option<thread::JoinHandle<Outcome>>,
    targets: Targets,
    outcome: Option<Outcome>,
}

struct Labels {
    missing: String,
    hit: String,
    ignored: String,
    count: bool,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            missing: "這份資料未記錄".into(),
            hit: "曾外洩".into(),
            ignored: "已排除".into(),
            count: true,
        }
    }
}

impl Labels {
    fn describe(&self, finding: Finding, excluded: bool) -> String {
        match finding {
            Finding::Skipped if excluded => self.ignored.clone(),
            Finding::Skipped => "略過空密碼".into(),
            Finding::Absent => self.missing.clone(),
            Finding::Hits(n) if self.count => format!("{}，已出現 {n} 次", self.hit),
            Finding::Hits(_) => self.hit.clone(),
            Finding::Possible => "Bloom 可能命中，請再用文字檔確認".into(),
        }
    }
}
impl Drop for Checker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Checker {
    fn included_targets(&self) -> Targets {
        Zeroizing::new(
            self.targets
                .iter()
                .zip(&self.excluded)
                .map(|(value, skip)| if *skip { None } else { *value })
                .collect(),
        )
    }

    fn show(&mut self, ui: &mut Ui, records: &[&Record]) {
        let current = Zeroizing::new(
            records
                .iter()
                .map(|record| target(record))
                .collect::<Vec<_>>(),
        );
        if self.targets != current {
            let labels = std::mem::take(&mut self.labels);
            *self = Self::default();
            self.labels = labels;
            self.excluded = vec![false; current.len()];
            self.targets = current;
        }
        ui.collapsing("狀態文字與次數", |ui| {
            ui.checkbox(&mut self.labels.count, "顯示外洩次數");
            for (title, label) in [
                ("未命中", &mut self.labels.missing),
                ("已命中", &mut self.labels.hit),
                ("排除", &mut self.labels.ignored),
            ] {
                ui.horizontal(|ui| {
                    ui.label(title);
                    ui.add(basekeepass::egui::TextEdit::singleline(label).char_limit(48));
                });
            }
        });
        if let Some(job) = self.job.take_if(|j| j.is_finished()) {
            self.outcome = Some(job.join().unwrap_or(Err(IO_ERROR)));
        }
        if self.job.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
            ui.label("正在處理本機資料…");
            if ui.button("取消").clicked() {
                self.cancel.store(true, Ordering::Relaxed);
            }
        } else {
            if ui.button("將 HIBP 文字檔建立為 Bloom 篩選檔").clicked()
                && let Some(input) = rfd::FileDialog::new()
                    .add_filter("文字檔", &["txt"])
                    .pick_file()
                && let Some(output) = rfd::FileDialog::new()
                    .add_filter("Bloom", &["bin"])
                    .set_file_name("hibp.bin")
                    .save_file()
            {
                self.cancel = Arc::default();
                self.outcome = None;
                let cancel = self.cancel.clone();
                match thread::Builder::new()
                    .spawn(move || build_filter(&input, &output, &cancel).map(|()| Vec::new()))
                {
                    Ok(job) => self.job = Some(job),
                    Err(_) => self.outcome = Some(Err("無法啟動建立工作。")),
                }
            }
            if self.job.is_none() && !records.is_empty() {
                ui.collapsing("逐筆排除本次不檢查的密碼", |ui| {
                    for (i, record) in records.iter().enumerate() {
                        if self.targets[i].is_some()
                            && ui
                                .checkbox(
                                    &mut self.excluded[i],
                                    format!("排除第 {} 筆 · {}", i + 1, record.title),
                                )
                                .changed()
                        {
                            self.outcome = None;
                        }
                    }
                });
            }
            if self
                .targets
                .iter()
                .zip(&self.excluded)
                .all(|(t, skip)| *skip || t.is_none())
            {
                ui.label("選取一筆或多筆含密碼的項目才能執行檢查。");
            } else if self.job.is_none() {
                for (label, ext) in [
                    ("選取本機 HIBP 文字檔並檢查", "txt"),
                    ("選取原版 Bloom 篩選檔並檢查", "bin"),
                ] {
                    if ui.button(label).clicked()
                        && let Some(path) =
                            rfd::FileDialog::new().add_filter(label, &[ext]).pick_file()
                    {
                        self.cancel = Arc::default();
                        self.outcome = None;
                        let cancel = self.cancel.clone();
                        let targets = self.included_targets();
                        let worker = thread::Builder::new().spawn(move || {
                            if !path.is_file() {
                                return Err(IO_ERROR);
                            }
                            let file = File::open(path).map_err(|_| IO_ERROR)?;
                            if ext == "bin" {
                                bloom(file, &targets, &cancel)
                            } else {
                                scan(
                                    BufReader::with_capacity(256 * 1024, file),
                                    &targets,
                                    &cancel,
                                )
                            }
                        });
                        match worker {
                            Ok(job) => self.job = Some(job),
                            Err(_) => self.outcome = Some(Err("無法啟動檢查。")),
                        }
                        break;
                    }
                }
            }
        }
        match &self.outcome {
            Some(Ok(outcomes)) if outcomes.is_empty() => {
                ui.label("已建立 Bloom 篩選檔。");
            }
            Some(Ok(outcomes)) => {
                let hits = outcomes
                    .iter()
                    .filter(|r| matches!(r, Finding::Hits(_)))
                    .count();
                let possible = outcomes
                    .iter()
                    .filter(|r| matches!(r, Finding::Possible))
                    .count();
                let skipped = outcomes
                    .iter()
                    .filter(|r| matches!(r, Finding::Skipped))
                    .count();
                ui.label(format!(
                    "已命中 {hits} 筆，Bloom 可能命中 {possible} 筆，排除或略過 {skipped} 筆。"
                ));
                ui.checkbox(&mut self.hits_only, "只列出已命中與可能命中項目");
                for (i, (record, result)) in records.iter().zip(outcomes).enumerate() {
                    if self.hits_only && !matches!(result, Finding::Hits(_) | Finding::Possible) {
                        continue;
                    }
                    let label = self.labels.describe(*result, self.excluded[i]);
                    ui.label(format!("{}　{label}", record.title));
                }
            }
            Some(Err(error)) => {
                ui.label(*error);
            }
            None => {}
        }
    }
}

impl Plugin for Checker {
    fn status(&self) -> &str {
        "本機密碼外洩檢查"
    }
    fn uses_draft(&self) -> bool {
        true
    }
    fn selection_kind(&self) -> Option<SelectionKind> {
        Some(SelectionKind::Passwords)
    }
    fn selection_ui(&mut self, ui: &mut Ui, rows: &[SelectedEntry]) -> Option<Vec<EntryTimes>> {
        self.show(ui, &rows.iter().map(|r| &r.record).collect::<Vec<_>>());
        None
    }
    fn ui(&mut self, ui: &mut Ui, draft: Option<&mut Record>) -> bool {
        if let Some(record) = draft {
            self.show(ui, &[record]);
        } else {
            self.show(ui, &[]);
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn exclusion_is_per_row_even_for_duplicate_passwords() {
        let mut checker = Checker::default();
        checker
            .targets
            .extend([Some([0xab; 20]), Some([0xab; 20]), None]);
        checker.excluded.extend([true, false, false]);
        let targets = checker.included_targets();
        let outcomes = scan(
            Cursor::new(format!("{}:42\n", "AB".repeat(20))),
            &targets,
            &checker.cancel,
        )
        .unwrap();
        assert_eq!(
            outcomes,
            [Finding::Skipped, Finding::Hits(42), Finding::Skipped]
        );
        checker.labels.ignored = "略".into();
        assert_eq!(checker.labels.describe(outcomes[0], true), "略");
        assert_eq!(checker.labels.describe(outcomes[2], false), "略過空密碼");
        assert!(checker.labels.describe(outcomes[1], false).contains("42"));
        checker.labels.count = false;
        assert_eq!(checker.labels.describe(outcomes[1], false), "曾外洩");
        assert!(
            checker
                .labels
                .describe(Finding::Possible, false)
                .contains("可能")
        );
    }
    #[test]
    fn one_pass_reports_duplicates_empty_passwords_absence_and_cancellation() {
        let cancel = AtomicBool::new(false);
        let targets = [
            Some([0xab; 20]),
            Some([0xcd; 20]),
            None,
            Some([0xab; 20]),
            Some([0; 20]),
        ];
        let data = format!("{}:3\r\n{}:9\n", "cd".repeat(20), "AB".repeat(20));
        assert_eq!(
            scan(data.as_bytes(), &targets, &cancel),
            Ok(vec![
                Finding::Hits(9),
                Finding::Hits(3),
                Finding::Skipped,
                Finding::Hits(9),
                Finding::Absent
            ])
        );
        for invalid in ["", "bad:57", &"1".repeat(100)] {
            assert!(scan(invalid.as_bytes(), &targets, &cancel).is_err());
        }
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(scan(data.as_bytes(), &targets, &cancel), Err(CANCEL));
    }
    #[test]
    fn creates_filter_on_disk_for_original_format_and_checks_results() {
        let folder = std::env::temp_dir().join(format!(
            "bloom-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let source = folder.join("input.txt");
        let bin = folder.join("output.bin");
        let cancel = AtomicBool::new(false);
        std::fs::write(&source, b"bad\n").unwrap();
        assert!(build_filter(&source, &bin, &cancel).is_err() && !bin.exists());
        let hash: [u8; 20] = Sha1::digest(b"fixture").into();
        std::fs::write(
            &source,
            format!(
                "{}:31\r\n{}:2\n",
                hex::encode_upper(hash),
                hex::encode([7; 20])
            ),
        )
        .unwrap();
        assert_eq!(
            build_filter(&source, &bin, &AtomicBool::new(true)),
            Err(CANCEL)
        );
        assert!(!bin.exists());
        build_filter(&source, &bin, &cancel).unwrap();
        assert!(build_filter(&source, &bin, &cancel).is_err());
        let file = File::open(&bin).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 28 + 8 * 1024 * 1024);
        assert_eq!(
            bloom(file, &[Some(hash), Some([7; 20]), Some([1; 20])], &cancel),
            Ok(vec![Finding::Possible, Finding::Possible, Finding::Absent])
        );
        std::fs::remove_file(bin).unwrap();
        std::fs::remove_file(source).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }
    #[test]
    fn bloom_reads_original_padded_format_and_refuses_truncation() {
        let cancel = AtomicBool::new(false);
        let mut data = vec![0; 28 + 8 * 1024 * 1024];
        data[..8].copy_from_slice(&100i64.to_le_bytes());
        data[8..12].copy_from_slice(&0.001f32.to_le_bytes());
        data[12..20].copy_from_slice(&1009u64.to_le_bytes());
        data[20..24].copy_from_slice(&4u32.to_le_bytes());
        for bit in [869, 457, 1006, 745] {
            data[28 + bit / 8] |= 1 << (bit % 8);
        }
        let targets = [Some([0; 20]), Some([3; 20]), None];
        assert_eq!(
            bloom(Cursor::new(&data), &targets, &cancel),
            Ok(vec![Finding::Possible, Finding::Absent, Finding::Skipped])
        );
        data.pop();
        assert_eq!(bloom(Cursor::new(&data), &targets, &cancel), Err(BAD_BLOOM));
    }
}
