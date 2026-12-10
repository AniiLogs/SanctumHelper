//! `plugin-pack <folder> <out.zip>`: a plug-in's folder as the zip aLogs downloads, its plugin.json checked first; prints
//! the id, version, size and sha256. For plug-in repositories' own builds (github.com/AniiLogs/SanctumHelper's workflow
//! runs it), which don't have aLogs' xtask; `cargo xtask plugin-pack` is the same in aLogs.

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, out] = args.as_slice() else {
        eprintln!("usage: plugin-pack <folder> <out.zip>");
        return std::process::ExitCode::from(2);
    };
    let (folder, out) = (std::path::Path::new(folder), std::path::Path::new(out));
    match alogs_plugins::package::pack(folder, out).and_then(|m| Ok((m, alogs_plugins::package::sha256_file(out)?))) {
        Ok((m, sha)) => {
            let size = std::fs::metadata(out).map(|f| f.len()).unwrap_or(0);
            println!("{} {} -> {} ({size} bytes, sha256 {sha})", m.id, m.version.unwrap_or_default(), out.display());
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
