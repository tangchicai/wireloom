fn main() {
    println!("cargo:rerun-if-changed=wireloom.rc");
    println!("cargo:rerun-if-changed=../../packaging/windows/wireloom.ico");
    #[cfg(target_os = "windows")]
    {
        let _ = embed_resource::compile("wireloom.rc", embed_resource::NONE);
    }
}
