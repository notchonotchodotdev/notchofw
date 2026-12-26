//! Writes what the Linux packages install from the app's own files (spec §22, `package`), then
//! prints the .deb's file name: `package <version> <Debian arch> <depends> <deb root> <AppDir>`.
//! `hosts/linux/package.sh` runs it.

use std::path::Path;
use std::{env, process};

use notcho_linux::package::{appimage_files, deb_files, deb_name, write};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let [version, arch, depends, root, appdir] = args.as_slice() else {
        eprintln!("usage: package <version> <arch> <depends> <deb root> <AppDir>");
        process::exit(2);
    };
    let written = write(Path::new(root), &deb_files(version, arch, depends))
        .and_then(|()| write(Path::new(appdir), &appimage_files()));
    if let Err(e) = written {
        eprintln!("package: {e}");
        process::exit(1);
    }
    println!("{}", deb_name(version, arch));
}
