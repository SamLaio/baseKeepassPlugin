mod plgx;

use plgx::Inventory;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use toml_edit::{DocumentMut, Item};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const FILE_LIMIT: u64 = 64 * 1024 * 1024;

fn fail<T>(message: &str) -> Result<T> {
    Err(message.to_owned().into())
}

fn reject_links(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        let meta = match fs::symlink_metadata(ancestor) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return fail("拒絕連結或重新解析點");
            }
        }
        if meta.is_symlink() {
            return fail("拒絕符號連結");
        }
    }
    Ok(())
}

fn load(path: &Path) -> Result<Vec<u8>> {
    reject_links(path)?;
    if !path.is_file() {
        return fail("輸入必須為一般檔案");
    }
    let mut data = Vec::new();
    File::open(path)?
        .take(FILE_LIMIT + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > FILE_LIMIT {
        return fail("檔案超過 64 MiB");
    }
    Ok(data)
}

fn safe_name(name: &str) -> bool {
    let capital = name.to_ascii_uppercase();
    (1..=100).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !matches!(
            capital.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONVERTER"
        )
        && !(capital.len() == 4
            && (capital.starts_with("COM") || capital.starts_with("LPT"))
            && capital.as_bytes()[3].is_ascii_digit())
}

fn from_dll(path: &Path, data: &[u8]) -> Result<Inventory> {
    let offset = u32::from_le_bytes(data.get(60..64).ok_or("DLL 遭截斷")?.try_into()?) as usize;
    if !data.starts_with(b"MZ")
        || !data
            .get(offset..)
            .is_some_and(|bytes| bytes.starts_with(b"PE\0\0"))
    {
        return fail("DLL 格式不正確");
    }
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("無效的 DLL 檔名")?;
    Ok(Inventory {
        name: name.into(),
        ..Default::default()
    })
}

fn rebase_manifest(source: &Path) -> Result<Vec<u8>> {
    let text = String::from_utf8(load(&source.join("Cargo.toml"))?)?;
    let mut manifest = text.parse::<DocumentMut>()?;
    if manifest
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(Item::as_str)
        .is_none()
    {
        return fail("模板缺少套件名稱");
    }
    for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(deps) = manifest.get_mut(kind).and_then(Item::as_table_like_mut) else {
            continue;
        };
        for (_, dep) in deps.iter_mut() {
            if let Some(item) = dep.get_mut("path")
                && let Some(path) = item.as_str()
            {
                let resolved = std::path::absolute(source.join(path))?;
                reject_links(&resolved)?;
                if !resolved.join("Cargo.toml").is_file() {
                    return fail("找不到模板的本機相依套件");
                }
                *item = toml_edit::value(resolved.to_str().ok_or("相依套件路徑不是 UTF-8")?);
            }
        }
    }
    Ok(manifest.to_string().into_bytes())
}

fn rust_sources(root: &Path, dir: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<()> {
    reject_links(dir)?;
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        reject_links(&path)?;
        if path.is_dir() {
            rust_sources(root, &path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push((path.strip_prefix(root)?.into(), load(&path)?));
        }
    }
    Ok(())
}

fn template(root: &Path, hash: &str) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let marker = root.join("SOURCE.sha256");
    reject_links(&marker)?;
    if !marker.try_exists()?
        || !String::from_utf8(load(&marker)?)?
            .trim()
            .eq_ignore_ascii_case(hash)
    {
        return Ok(Vec::new());
    }
    for file in ["Cargo.toml", "src/lib.rs"] {
        let path = root.join(file);
        reject_links(&path)?;
        if !path.is_file() || path.metadata()?.len() == 0 {
            return Ok(Vec::new());
        }
    }
    let mut files = vec![(PathBuf::from("Cargo.toml"), rebase_manifest(root)?)];
    rust_sources(root, &root.join("src"), &mut files)?;
    for name in [
        "SOURCE.sha256",
        "Cargo.lock",
        "plugin.json",
        "README.md",
        "LICENSE",
    ] {
        let path = root.join(name);
        reject_links(&path)?;
        if path.try_exists()? {
            files.push((PathBuf::from(name), load(&path)?));
        }
    }
    Ok(files)
}

fn report(info: &Inventory, hash: &str, status: &str) -> String {
    let mut text = format!(
        "# {} 移植報告\n\n狀態為**{}**。\n\n原檔 SHA-256 為 \x60{}\x60。\n\n",
        info.name, status, hash
    );
    if info.external > 0 {
        text.push_str(&format!(
            "偵測到 {} 個外部相對參照，僅在記憶體中分析封裝內容，未存取該路徑。\n\n",
            info.external
        ));
    }
    if info.sources == 0 {
        text.push_str("未分析 C# 原始碼。DLL 僅供核對原檔指紋。\n");
    } else {
        text.push_str(&format!(
            "已靜態分析 {} 個 C# 檔案，以下為辨識到的宣告。\n\n",
            info.sources
        ));
        for (label, items) in [
            ("組件版本", &info.versions),
            ("外掛入口類別", &info.plugins),
            ("類別", &info.classes),
            ("內含 DLL", &info.libraries),
        ] {
            let list = items
                .iter()
                .map(|s| format!("\x60{s}\x60"))
                .collect::<Vec<_>>()
                .join("、");
            text.push_str(&format!(
                "- {label}　{}\n",
                if list.is_empty() { "未辨識" } else { &list }
            ));
        }
        text.push_str(&format!(
            "\n已轉譯 {} 個列舉，另略過 {} 個不支援或同名的宣告。",
            info.enums.len(),
            info.skipped
        ));
        if !info.enums.is_empty() {
            text.push_str("列舉常數見 \x60translated_enums.rs\x60，須人工核對後再整合。");
        }
        text.push('\n');
    }
    text.push_str("\n轉換工具不會執行原始外掛或建置命令。需另行建置並驗收功能。\n");
    text
}

fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    reject_links(path)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    File::create_new(path)?.write_all(data)?;
    Ok(())
}

fn convert(input: &Path, output: &Path, library: &Path) -> Result<()> {
    let ext = input
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "plgx" | "dll")
        || input
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("CsvHelper.dll"))
    {
        return Ok(());
    }
    let data = load(input)?;
    let info = if ext == "plgx" {
        plgx::parse(&data)?
    } else {
        from_dll(input, &data)?
    };
    if !safe_name(&info.name) {
        return fail("外掛名稱不安全");
    }
    let hash = Sha256::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let files = template(&library.join(&info.name), &hash)?;
    let status = if files.is_empty() {
        "待移植"
    } else {
        "已套用相符的 Rust 模板"
    };
    let dir = output.join(&info.name);
    reject_links(&dir)?;
    fs::create_dir(&dir)?;
    for (name, data) in files {
        write_new(&dir.join(name), &data)?;
    }
    if !info.enums.is_empty() {
        let enums = info.enums.values().map(String::as_str).collect::<String>();
        write_new(&dir.join("translated_enums.rs"), enums.as_bytes())?;
    }
    write_new(
        &dir.join("PORTING.md"),
        report(&info, &hash, status).as_bytes(),
    )?;
    println!("{}　{}　{}", info.name, status, hash);
    Ok(())
}

fn validate_output(input: &Path, output: &Path, library: &Path) -> Result<()> {
    reject_links(input)?;
    reject_links(output)?;
    let source = if input.is_dir() {
        input
    } else {
        input.parent().ok_or("找不到來源目錄")?
    };
    let mut ancestor = output;
    while !ancestor.try_exists()? {
        let part = ancestor
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("無效的輸出路徑")?;
        if part.ends_with([' ', '.']) || part.contains(':') {
            return fail("無效的輸出路徑");
        }
        ancestor = ancestor.parent().ok_or("輸出目錄缺少有效的上層目錄")?;
    }
    // 先解析既有目錄的別名，再以目錄元件為界比較，避免把同前綴的鄰近目錄誤判為子目錄。
    let canonical = |path: &Path| -> Result<PathBuf> {
        let path = path.canonicalize()?;
        #[cfg(windows)]
        let path = PathBuf::from(path.to_str().ok_or("路徑不是 UTF-8")?.to_lowercase());
        Ok(path)
    };
    let resolved = canonical(ancestor)?;
    if resolved.starts_with(canonical(library)?) || resolved.starts_with(canonical(source)?) {
        return fail("輸出位置不得位於模板庫或輸入目錄內");
    }
    Ok(())
}

fn run() -> Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let [input, output] = args.as_slice() else {
        return fail("用法為 basekeepass-convert <原檔或目錄> <輸出目錄>");
    };
    let input = std::path::absolute(input)?;
    let output = std::path::absolute(output)?;
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    validate_output(&input, &output, library)?;
    let mut paths = BTreeSet::new();
    if input.is_dir() {
        for item in fs::read_dir(&input)? {
            let item = item?;
            if !item.file_type()?.is_dir() {
                paths.insert(item.path());
            }
        }
    } else {
        if !input.is_file()
            || !input.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("plgx") || ext.eq_ignore_ascii_case("dll")
            })
        {
            return fail("請提供現有 PLGX、DLL 檔案或資料夾");
        }
        paths.insert(input.clone());
    }
    fs::create_dir_all(&output)?;
    validate_output(&input, &output, library)?;
    let mut failed = false;
    for path in paths {
        if let Err(error) = convert(&path, &output, library) {
            eprintln!(
                "無法處理 {:?}，{error}",
                path.file_name().unwrap_or_default()
            );
            failed = true;
        }
    }
    if failed {
        return fail("部分檔案未完成，已保留其他結果");
    }
    Ok(())
}

fn main() -> ExitCode {
    if let Err(e) = run() {
        eprintln!("{e}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_output_in_source_and_template_directories() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let library = dir.path().join("Library");
        let source = dir.path().join("CaseFolder");
        let file = source.join("Demo.plgx");
        fs::create_dir(&library)?;
        write_new(&file, b"demo")?;
        for input in [&source, &file] {
            assert!(validate_output(input, &source.join("result"), &library).is_err());
            assert!(validate_output(input, &library.join("new/subdir"), &library).is_err());
            #[cfg(windows)]
            {
                assert!(
                    validate_output(input, &dir.path().join("CASEFOLDER/result"), &library)
                        .is_err()
                );
                assert!(
                    validate_output(input, &dir.path().join("LIBRARY/result"), &library).is_err()
                );
            }
            validate_output(input, &dir.path().join("CaseFolder-output"), &library)?;
        }
        Ok(())
    }

    #[test]
    fn only_matching_template_produces_a_crate_and_never_overwrites() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let input = tmp.path().join("Demo.dll");
        let output = tmp.path().join("converted");
        let library = tmp.path().join("library");
        let plugin = library.join("Demo");
        fs::create_dir(&output)?;
        let mut dll = vec![0; 64];
        dll[..2].copy_from_slice(b"MZ");
        dll[60..64].copy_from_slice(&64u32.to_le_bytes());
        dll.extend(b"PE\0\0");
        write_new(&input, &dll)?;
        let hash = Sha256::digest(&dll)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<String>();
        write_new(&plugin.join("SOURCE.sha256"), hash.as_bytes())?;
        assert!(template(&plugin, &hash).unwrap().is_empty());
        write_new(
            &library.join("Host/Cargo.toml"),
            b"[package]\nname='host'\nversion='0.1.0'",
        )?;
        write_new(
            &plugin.join("Cargo.toml"),
            b"[package]\nname='demo'\nversion='0.1.0'\n[dependencies]\nhost={path='../Host'}",
        )?;
        write_new(&plugin.join("src/lib.rs"), b"pub fn answer() -> i32 { 42 }")?;
        write_new(&plugin.join("plugin.json"), br#"{"name":"Demo"}"#)?;
        write_new(&plugin.join("src/do-not-copy.dll"), &dll)?;
        write_new(&plugin.join("src/demo.kdbx"), b"unused")?;
        convert(&input, &output, &library)?;
        let converted = output.join("Demo");
        let manifest = fs::read_to_string(converted.join("Cargo.toml"))?.parse::<DocumentMut>()?;
        let host = Path::new(manifest["dependencies"]["host"]["path"].as_str().unwrap());
        assert!(host.is_absolute());
        assert_eq!(host.canonicalize()?, library.join("Host").canonicalize()?);
        assert_eq!(
            fs::read(converted.join("plugin.json"))?,
            br#"{"name":"Demo"}"#
        );
        assert_eq!(
            fs::read(converted.join("src/lib.rs"))?,
            fs::read(plugin.join("src/lib.rs"))?
        );
        assert_eq!(fs::read_dir(converted.join("src"))?.count(), 1);
        assert!(convert(&input, &output, &library).is_err());
        assert!(write_new(&converted.join("src/lib.rs"), b"changed").is_err());
        let unknown = tmp.path().join("unknown");
        fs::create_dir(&unknown)?;
        dll.push(1);
        fs::write(&input, dll)?;
        convert(&input, &unknown, &library)?;
        assert!(!unknown.join("Demo/Cargo.toml").exists());
        assert!(!unknown.join("Demo/plugin.json").exists());
        assert!(fs::read_to_string(unknown.join("Demo/PORTING.md"))?.contains("待移植"));
        Ok(())
    }

    #[test]
    fn refuses_bad_dll_and_untrusted_names() {
        assert!(from_dll(Path::new("Demo.dll"), b"bad").is_err());
        for name in [
            "",
            "..",
            "../Demo",
            r"path\Demo",
            "Demo:stream",
            "NUL",
            "COM1",
            "Converter",
        ] {
            assert!(!safe_name(name));
        }
    }
}
