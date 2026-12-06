//! Shared container runtime detection (docker / podman) without coupling sandbox to devcontainer.

pub fn detect_container_runtime() -> Option<&'static str> {
    let paths = std::env::var_os("PATH")?;
    ["docker", "podman"]
        .into_iter()
        .find(|&bin| std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file()))
}
