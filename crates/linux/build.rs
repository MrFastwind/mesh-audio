use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=src/pipewire_audio.c");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let obj = out_dir.join("pipewire_audio.o");
    let lib = out_dir.join("libmesh_audio_pipewire.a");

    let cflags = Command::new("pkg-config")
        .args(["--cflags", "libpipewire-0.3"])
        .output()
        .expect("pkg-config libpipewire-0.3 --cflags");
    if !cflags.status.success() {
        panic!("libpipewire-0.3 development package required");
    }
    let cflags = String::from_utf8_lossy(&cflags.stdout);
    let mut cc = Command::new(env::var("CC").unwrap_or_else(|_| "cc".into()));
    cc.args(["-O2", "-fPIC", "-c", "src/pipewire_audio.c", "-o"])
        .arg(&obj);
    for flag in cflags.split_whitespace() {
        cc.arg(flag);
    }
    let status = cc.status().expect("compile pipewire_audio.c");
    if !status.success() {
        panic!("failed to compile pipewire_audio.c");
    }
    let status = Command::new("ar")
        .arg("rcs")
        .arg(&lib)
        .arg(&obj)
        .status()
        .expect("archive pipewire_audio");
    if !status.success() {
        panic!("failed to archive pipewire_audio");
    }
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=mesh_audio_pipewire");
    let libs = Command::new("pkg-config")
        .args(["--libs-only-l", "libpipewire-0.3"])
        .output()
        .expect("pkg-config libpipewire-0.3 --libs-only-l");
    for lib in String::from_utf8_lossy(&libs.stdout).split_whitespace() {
        if let Some(name) = lib.strip_prefix("-l") {
            println!("cargo:rustc-link-lib=dylib={name}");
        }
    }
    println!("cargo:rustc-link-lib=dylib=pthread");
    println!("cargo:rustc-link-lib=dylib=m");
}
