//! Embeds the LatticeLog icon in the Windows executables (Explorer, the Start menu shortcut and the MSI show it).
//! A toolchain without a resource compiler still builds, without the icon, and says so.

fn main() {
    println!("cargo:rerun-if-changed=assets/latticelog.rc");
    println!("cargo:rerun-if-changed=assets/latticelog.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    match embed_resource::compile("assets/latticelog.rc", embed_resource::NONE) {
        embed_resource::CompilationResult::Ok | embed_resource::CompilationResult::NotWindows => {}
        other => println!("cargo:warning=the icon was not embedded: {other}"),
    }
}
