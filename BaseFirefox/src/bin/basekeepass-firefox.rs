#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use basefirefox::pipe;
    use std::{env, io, path::Path};

    let mut args = env::args_os().skip(1);
    let response = match (args.next(), args.next(), args.next(), env::current_exe()) {
        (Some(manifest), Some(id), None, Ok(exe))
            if id == "basefirefox@basekeepass.local"
                && Path::new(&manifest).is_absolute()
                && manifest.eq_ignore_ascii_case(
                    exe.with_file_name("basekeepass.firefox.json").as_os_str(),
                ) =>
        {
            pipe::relay(io::stdin().lock()).ok()
        }
        _ => None,
    };
    let _ = pipe::write_frame(
        io::stdout().lock(),
        response
            .as_ref()
            .map_or(br#"{"status":"offline"}"#, |bytes| bytes.as_slice()),
    );
}

#[cfg(not(windows))]
fn main() {}
