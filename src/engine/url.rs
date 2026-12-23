use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

static PLAYLIST_REGEX: OnceLock<Regex> = OnceLock::new();
static VIDEO_REGEX: OnceLock<Regex> = OnceLock::new();

fn get_playlist_regex() -> &'static Regex {
    PLAYLIST_REGEX.get_or_init(|| Regex::new(r"[?&]list=([a-zA-Z0-9_-]+)").unwrap())
}

fn get_video_regex() -> &'static Regex {
    VIDEO_REGEX.get_or_init(|| Regex::new(r"(?:v=|shorts/|youtu\.be/)([a-zA-Z0-9_-]{11})").unwrap())
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum UrlType {
    VIDEO,
    PLAYLIST,
    VIDEO_WITH_PLAYLIST,
    INVALID,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct UrlValidationResult {
    pub valid: bool,
    pub url_type: UrlType,
    pub is_playlist: bool,
    pub video_id: Option<String>,
    pub playlist_id: Option<String>,
    pub message: String,
}

/// Extracts the lowercase hostname from an http(s) URL (strips userinfo, port, path, query, fragment).
fn extract_host(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if host_port.starts_with('[') {
        host_port.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        None
    } else {
        Some(host)
    }
}

fn is_youtube_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtu.be"
    )
}

pub fn validate_url(url: &str) -> UrlValidationResult {
    validate_url_with_mode(url, false)
}

pub fn validate_url_with_mode(url: &str, allow_any_site: bool) -> UrlValidationResult {
    let trimmed = url.trim();

    if trimmed.is_empty() {
        return UrlValidationResult {
            valid: false,
            url_type: UrlType::INVALID,
            is_playlist: false,
            video_id: None,
            playlist_id: None,
            message: "URL cannot be empty".into(),
        };
    }

    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return UrlValidationResult {
            valid: false,
            url_type: UrlType::INVALID,
            is_playlist: false,
            video_id: None,
            playlist_id: None,
            message: "URL must start with http:// or https://".into(),
        };
    }

    let host = match extract_host(trimmed) {
        Some(h) if h.contains('.') => h,
        _ => {
            return UrlValidationResult {
                valid: false,
                url_type: UrlType::INVALID,
                is_playlist: false,
                video_id: None,
                playlist_id: None,
                message: "URL does not contain a valid hostname".into(),
            };
        }
    };

    if !is_youtube_host(host) {
        if allow_any_site {
            return UrlValidationResult {
                valid: true,
                url_type: UrlType::VIDEO,
                is_playlist: false,
                video_id: None,
                playlist_id: None,
                message: format!("Valid media URL detected ({})", host),
            };
        }
        return UrlValidationResult {
            valid: false,
            url_type: UrlType::INVALID,
            is_playlist: false,
            video_id: None,
            playlist_id: None,
            message: "Only YouTube video and playlist URLs are supported".into(),
        };
    }

    let playlist_param_regex = get_playlist_regex();
    let video_param_regex = get_video_regex();

    let found_playlist_id = playlist_param_regex
        .captures(trimmed)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());
    let found_video_id = video_param_regex
        .captures(trimmed)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());

    if found_video_id.is_some() && found_playlist_id.is_some() {
        return UrlValidationResult {
            valid: true,
            url_type: UrlType::VIDEO_WITH_PLAYLIST,
            is_playlist: true,
            video_id: found_video_id,
            playlist_id: found_playlist_id,
            message: "YouTube Video with Playlist parameter detected".into(),
        };
    }

    if found_playlist_id.is_some()
        && (trimmed.contains("youtube.com/playlist") || trimmed.contains("list="))
    {
        return UrlValidationResult {
            valid: true,
            url_type: UrlType::PLAYLIST,
            is_playlist: true,
            video_id: None,
            playlist_id: found_playlist_id,
            message: "Valid YouTube Playlist detected".into(),
        };
    }

    if let Some(v_id) = found_video_id {
        return UrlValidationResult {
            valid: true,
            url_type: UrlType::VIDEO,
            is_playlist: false,
            video_id: Some(v_id),
            playlist_id: None,
            message: "Valid YouTube Video detected".into(),
        };
    }

    UrlValidationResult {
        valid: false,
        url_type: UrlType::INVALID,
        is_playlist: false,
        video_id: None,
        playlist_id: None,
        message: "Please enter a valid YouTube video or playlist URL".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_youtube_video_url() {
        let res = validate_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert!(res.valid);
        assert_eq!(res.url_type, UrlType::VIDEO);
        assert_eq!(res.video_id, Some("dQw4w9WgXcQ".to_string()));
    }

    #[test]
    fn test_valid_youtube_playlist_url() {
        let res = validate_url("https://www.youtube.com/playlist?list=PL3rVcngGfeeqE5H9N9");
        assert!(res.valid);
        assert_eq!(res.url_type, UrlType::PLAYLIST);
        assert_eq!(res.playlist_id, Some("PL3rVcngGfeeqE5H9N9".to_string()));
    }

    #[test]
    fn test_video_with_playlist_param_url() {
        let res =
            validate_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL3rVcngGfeeqE5H9N9");
        assert!(res.valid);
        assert_eq!(res.url_type, UrlType::VIDEO_WITH_PLAYLIST);
        assert_eq!(res.video_id, Some("dQw4w9WgXcQ".to_string()));
        assert_eq!(res.playlist_id, Some("PL3rVcngGfeeqE5H9N9".to_string()));
    }

    #[test]
    fn test_invalid_url() {
        let res = validate_url("https://example.com");
        assert!(!res.valid);
        assert_eq!(res.url_type, UrlType::INVALID);
    }

    #[test]
    fn test_no_protocol_url() {
        let res = validate_url("www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert!(!res.valid);
    }

    #[test]
    fn test_spoofed_youtube_host_rejected() {
        let res = validate_url("https://evil.com/youtube.com/watch?v=dQw4w9WgXcQ");
        assert!(!res.valid);
        assert_eq!(res.url_type, UrlType::INVALID);

        let res2 = validate_url("https://notyoutube.com/watch?v=dQw4w9WgXcQ");
        assert!(!res2.valid);
    }

    #[test]
    fn test_any_site_mode_accepts_external_host() {
        let res = validate_url_with_mode("https://vimeo.com/123456789", true);
        assert!(res.valid);
        assert_eq!(res.url_type, UrlType::VIDEO);
    }
}
