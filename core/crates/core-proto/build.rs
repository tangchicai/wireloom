use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Use vendored protoc unless the environment explicitly provides PROTOC
    if std::env::var_os("PROTOC").is_none() {
        let protoc_path = protoc_bin_vendored::protoc_bin_path()?;
        // SAFETY: build script runs single-threaded before spawning prost-build.
        unsafe {
            std::env::set_var("PROTOC", protoc_path);
        }
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let proto_root = manifest_dir.join("../../../proto");

    let protos = [
        proto_root.join("ipc/v1/envelope.proto"),
        proto_root.join("ipc/v1/network.proto"),
        proto_root.join("ipc/v1/chat.proto"),
        proto_root.join("ipc/v1/storage.proto"),
        proto_root.join("ipc/v1/media.proto"),
        proto_root.join("ipc/v1/forza.proto"),
        proto_root.join("ipc/v1/games.proto"),
        proto_root.join("wire/v1/handshake.proto"),
        proto_root.join("wire/v1/pex.proto"),
        proto_root.join("wire/v1/sync.proto"),
        proto_root.join("wire/v1/media_ctl.proto"),
        proto_root.join("wire/v1/games_wire.proto"),
    ];

    for proto in &protos {
        println!("cargo:rerun-if-changed={}", proto.display());
    }

    prost_build::Config::new().compile_protos(&protos, &[&proto_root])?;
    Ok(())
}
