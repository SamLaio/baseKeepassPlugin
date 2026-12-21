use crate::{Result, fail};
use flate2::bufread::GzDecoder;
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    sync::LazyLock,
};

const HEADER: [u8; 12] = [0x19, 0x07, 0xd9, 0x65, 0x03, 0x05, 0xdd, 0x3d, 0, 0, 1, 0];
const SOURCE_LIMIT: usize = 4 * 1024 * 1024;
const TOTAL_LIMIT: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub struct Inventory {
    pub name: String,
    pub sources: usize,
    pub classes: BTreeSet<String>,
    pub plugins: BTreeSet<String>,
    pub versions: BTreeSet<String>,
    pub libraries: BTreeSet<String>,
    pub external: usize,
    pub enums: BTreeMap<String, String>,
    pub skipped: usize,
}

fn tlv<'a>(data: &mut &'a [u8]) -> Result<(u16, &'a [u8])> {
    let header = data.split_off(..6).ok_or("PLGX 標記不完整")?;
    let len = u32::from_le_bytes(header[2..].try_into()?);
    let bytes = data.split_off(..len as usize).ok_or("PLGX 內容遭截斷")?;
    Ok((u16::from_le_bytes(header[..2].try_into()?), bytes))
}

fn file(mut bytes: &[u8]) -> Result<(&str, &[u8])> {
    let (1, path) = tlv(&mut bytes)? else {
        return fail("缺少檔案名稱");
    };
    let (2, blob) = tlv(&mut bytes)? else {
        return fail("缺少檔案資料");
    };
    if tlv(&mut bytes)? != (0, &[][..]) || !bytes.is_empty() {
        return fail("檔案結尾不正確");
    }
    let path = std::str::from_utf8(path)?;
    if path.len() > 1024
        || path.contains(':')
        || path.chars().any(char::is_control)
        || path.split(['/', '\\']).any(str::is_empty)
    {
        return fail("不安全的封裝路徑");
    }
    Ok((path, blob))
}

pub fn parse(mut bytes: &[u8]) -> Result<Inventory> {
    bytes = bytes
        .strip_prefix(&HEADER)
        .ok_or("不支援的 PLGX 檔頭或版本")?;
    let mut info = Inventory::default();
    let mut stage = 0;
    let mut total = 0;
    let mut paths = BTreeSet::new();
    for _ in 0..4096 {
        match tlv(&mut bytes)? {
            (0, []) if stage == 2 && bytes.is_empty() && !paths.is_empty() => return Ok(info),
            (2, name) if stage == 0 && info.name.is_empty() && !name.is_empty() => {
                info.name = std::str::from_utf8(name)?.into()
            }
            (1 | 6..=14, _) if stage == 0 => {} // 原始建置命令一律忽略。
            (3, []) if stage == 0 && !info.name.is_empty() => stage = 1,
            (5, []) if stage == 1 => stage = 2,
            (4, data) if stage == 1 => {
                let (path, blob) = file(data)?;
                if !paths.insert(path.to_ascii_lowercase()) {
                    return fail("重複的封裝路徑");
                }
                // PLGX 可內嵌上層專案檔案，僅用末段判斷型別，絕不以封裝路徑存取磁碟。
                if path.split(['/', '\\']).any(|part| part == "..") {
                    info.external += 1;
                }
                let name = path.rsplit(['/', '\\']).next().unwrap();
                if matches!(name, "." | "..") {
                    return fail("封裝檔名無效");
                }
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".dll")
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "._- ".contains(c))
                {
                    info.libraries.insert(name.into());
                }
                if lower.ends_with(".cs") {
                    let mut source = Vec::new();
                    let mut decoder = GzDecoder::new(blob);
                    decoder
                        .by_ref()
                        .take((SOURCE_LIMIT + 1) as u64)
                        .read_to_end(&mut source)?;
                    total += source.len();
                    if source.len() > SOURCE_LIMIT
                        || total > TOTAL_LIMIT
                        || !decoder.into_inner().is_empty()
                    {
                        return fail("C# 內容過大或壓縮格式不符");
                    }
                    info.sources += 1;
                    info.inspect(&String::from_utf8_lossy(&source));
                }
            }
            _ => return fail("PLGX 區段或結尾不正確"),
        }
    }
    fail("PLGX 區段過多")
}

static COMMENTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)/\*.*?\*/|//[^\r\n]*|@"(?:""|[^"])*"|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#)
        .unwrap()
});
static CLASS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bclass\s+([A-Za-z_][A-Za-z_0-9]{0,127})\b(?:\s*:\s*(?:\w+\.)*(Plugin)\b)?")
        .unwrap()
});
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*\[\s*assembly\s*:\s*Assembly(?:File)?Version\s*\(\s*"([0-9.*]{1,64})""#)
        .unwrap()
});
static ENUM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\benum\s+([a-zA-Z_][a-zA-Z_0-9]{0,127})\s*(:\s*\w+\s*)?\{([^{}]*)\}").unwrap()
});

impl Inventory {
    fn inspect(&mut self, source: &str) {
        let source = source.trim_start_matches('\u{feff}');
        self.versions
            .extend(VERSION.captures_iter(source).map(|c| c[1].to_owned()));
        let code = COMMENTS.replace_all(source, " ");
        for c in CLASS.captures_iter(&code) {
            self.classes.insert(c[1].into());
            if c.get(2).is_some() {
                self.plugins.insert(c[1].into());
            }
        }
        for c in ENUM.captures_iter(&code) {
            let name = &c[1];
            let base = c.get(2).map(|m| m.as_str()[1..].trim()).unwrap_or("int");
            if base == "int"
                && !self.enums.contains_key(name)
                && let Some(code) = translate(name, &c[3])
            {
                self.enums.insert(name.into(), code);
            } else {
                self.skipped += 1;
            }
        }
    }
}

fn ident(word: &str) -> bool {
    !matches!(word, "" | "_" | "self" | "Self" | "super" | "crate")
        && word.len() <= 128
        && !word.as_bytes()[0].is_ascii_digit()
        && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn translate(name: &str, body: &str) -> Option<String> {
    if !ident(name) {
        return None;
    }
    let body = body.trim();
    let mut names = BTreeSet::new();
    let mut values = BTreeSet::new();
    let mut next = Some(0i32);
    let mut output =
        format!("#[allow(non_camel_case_types)]\n#[repr(i32)]\npub enum r#{name} {{\n");
    for member in body.strip_suffix(',').unwrap_or(body).split(',') {
        let (label, value) = if let Some((label, literal)) = member.split_once('=') {
            let literal = literal.trim();
            let value = match literal
                .strip_prefix("0x")
                .or_else(|| literal.strip_prefix("0X"))
            {
                Some(hex) => i32::from_str_radix(hex, 16).ok()?,
                None => literal.parse::<i32>().ok()?,
            };
            (label.trim(), value)
        } else {
            (member.trim(), next?)
        };
        if !ident(label) || !names.insert(label) || !values.insert(value) {
            return None;
        }
        next = value.checked_add(1);
        output.push_str(&format!("    r#{label} = {value},\n"));
    }
    output.push_str("}\n\n");
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    fn append(bytes: &mut Vec<u8>, tag: u16, data: &[u8]) {
        bytes.extend(tag.to_le_bytes());
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
    }

    fn sample(path: &str, code: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(code).unwrap();
        let mut file = Vec::new();
        append(&mut file, 1, path.as_bytes());
        append(&mut file, 2, &encoder.finish().unwrap());
        append(&mut file, 0, &[]);
        let mut bytes = HEADER.to_vec();
        for (tag, data) in [
            (2, &b"Demo"[..]),
            (13, b"ignored"),
            (3, b""),
            (4, &file),
            (5, b""),
            (0, b""),
        ] {
            append(&mut bytes, tag, data);
        }
        bytes
    }

    #[test]
    fn reads_source_and_only_converts_supported_enums() {
        let bytes = sample(
            "code/demo.cs",
            br#"[assembly: AssemblyVersion("1.0")]
        public class DemoExt : KeePass.Plugins.Plugin {
            // enum Fake { Nope }
            enum State { Ready, Busy = 0x10, Done, Fail = -1, }
            enum Unsupported { A=1<<2 }
            enum Alias { A=1, B=1 }
        }"#,
        );
        let info = parse(&bytes).unwrap();
        assert!(info.plugins.contains("DemoExt"));
        assert!(info.versions.contains("1.0"));
        assert_eq!(info.skipped, 2);
        assert_eq!(info.enums.len(), 1);
        assert_eq!(
            info.enums["State"],
            "#[allow(non_camel_case_types)]\n#[repr(i32)]\npub enum r#State {\n    r#Ready = 0,\n    r#Busy = 16,\n    r#Done = 17,\n    r#Fail = -1,\n}\n\n"
        );
    }

    #[test]
    fn rejects_truncated_unsafe_and_oversized_data() {
        let bytes = sample("a.cs", b"class A {}");
        for n in 0..bytes.len() {
            assert!(parse(&bytes[..n]).is_err());
        }
        assert!(parse(&sample("/escape.cs", b"")).is_err());
        assert_eq!(
            parse(&sample(r"..\lib\extra.cs", b"//\xC9"))
                .unwrap()
                .external,
            1
        );
        assert!(parse(&sample("a.cs", &vec![b'a'; SOURCE_LIMIT + 1])).is_err());
    }
}
