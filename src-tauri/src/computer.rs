pub fn kind() -> &'static str {
    if cfg!(target_os = "macos") {
        "mac"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

pub fn word() -> &'static str {
    if cfg!(target_os = "android") {
        "phone"
    } else if cfg!(target_os = "macos") {
        "Mac"
    } else if cfg!(target_os = "windows") {
        "PC"
    } else {
        "computer"
    }
}

pub fn this() -> String {
    format!("this {}", word())
}

pub fn the() -> String {
    format!("the {}", word())
}
