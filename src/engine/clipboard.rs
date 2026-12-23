use super::url::{validate_url_with_mode, UrlValidationResult};

/// Reads raw text from the OS clipboard using native system utilities.
/// Returns `None` if the clipboard is empty, unavailable, or contains non-text data.
pub fn read_clipboard_text() -> Option<String> {
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("pbpaste").output().ok()?;

    #[cfg(target_os = "windows")]
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-Clipboard"])
        .output()
        .ok()?;

    #[cfg(all(unix, not(target_os = "macos")))]
    let output = std::process::Command::new("wl-paste")
        .arg("--no-newline")
        .output()
        .or_else(|_| {
            std::process::Command::new("xclip")
                .args(["-selection", "clipboard", "-o"])
                .output()
        })
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Checks if the given text contains a valid downloadable URL (returns first valid match).
pub fn detect_url_in_text(
    text: &str,
    allow_any_site: bool,
) -> Option<(String, UrlValidationResult)> {
    for candidate in split_pasted_urls(text) {
        let res = validate_url_with_mode(&candidate, allow_any_site);
        if res.valid {
            return Some((candidate, res));
        }
    }
    None
}

/// Reads the OS clipboard and returns the first valid downloadable URL if present.
pub fn detect_clipboard_url(allow_any_site: bool) -> Option<(String, UrlValidationResult)> {
    let text = read_clipboard_text()?;
    detect_url_in_text(&text, allow_any_site)
}

/// Splits user-pasted input into individual trimmed tokens (supports spaces, commas, or newlines).
pub fn split_pasted_urls(input: &str) -> Vec<String> {
    input
        .split(|c: char| c.is_whitespace() || c == ',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_pasted_urls_multiple() {
        let raw = "https://youtu.be/dQw4w9WgXcQ\n  https://www.youtube.com/watch?v=9bZkp7q19f0 , https://youtu.be/3JZ_D3ELwOQ";
        let urls = split_pasted_urls(raw);
        assert_eq!(urls.len(), 3);
        assert_eq!(urls[0], "https://youtu.be/dQw4w9WgXcQ");
        assert_eq!(urls[1], "https://www.youtube.com/watch?v=9bZkp7q19f0");
        assert_eq!(urls[2], "https://youtu.be/3JZ_D3ELwOQ");
    }

    #[test]
    fn test_detect_url_in_text_finds_youtube_url() {
        let found = detect_url_in_text("check this out https://youtu.be/dQw4w9WgXcQ thanks", false);
        assert!(found.is_some());
        let (url, res) = found.unwrap();
        assert_eq!(url, "https://youtu.be/dQw4w9WgXcQ");
        assert_eq!(res.video_id.as_deref(), Some("dQw4w9WgXcQ"));
    }

    #[test]
    fn test_detect_url_in_text_ignores_spoofed_host() {
        let found = detect_url_in_text("https://evil.com/youtube.com/watch?v=dQw4w9WgXcQ", false);
        assert!(found.is_none());
    }

    #[test]
    fn test_detect_url_in_text_any_site_mode() {
        let found = detect_url_in_text("https://vimeo.com/123456789", true);
        assert!(found.is_some());
    }
}
