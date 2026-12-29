//! Environment switches shared by gameplay and display policies.
pub(crate) fn enabled(name: &str, default: bool) -> bool {
    match std::env::var(name).as_deref() {
        Ok("0" | "off") => false,
        Ok("1" | "on") => true,
        _ => default,
    }
}

pub(crate) fn studio() -> bool {
    std::env::var_os("FRONTIER_STUDIO").is_some()
}
