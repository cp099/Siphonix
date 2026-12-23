use chrono::Utc;
use colored::*;
use indicatif::{ProgressBar, ProgressStyle};
use inquire::Text;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::cli::{
    clear_screen, print_banner, prompt_numbered_choice, run_diagnostics, run_history,
    run_update_check, truncate_str,
};
use crate::db::repository::DbPreset;
use crate::db::DbRepository;
use crate::engine::builder::{CommandBuilder, DownloadRequest};
use crate::engine::clipboard::{detect_clipboard_url, split_pasted_urls};
use crate::engine::detector::{EngineDetector, EnginePaths};
use crate::engine::error::EngineError;
use crate::engine::info::inspect_url;
use crate::engine::manager::DownloadManager;
use crate::engine::notify::send_notification;
use crate::engine::options::{
    AudioOptions, DownloadOptions, ExpertOptions, MetadataOptions, OutputOptions, SubtitleOptions,
    VideoOptions,
};
use crate::engine::playlist::PlaylistInspector;
use crate::engine::runner::OutputParser;
use crate::engine::url::{validate_url_with_mode, UrlType};
use crate::library::LibraryService;
use crate::queue::job::DownloadJob;
use crate::queue::state::JobState;

#[derive(Clone)]
struct QuickPreset {
    name: String,
    is_video: bool,
    format: String,
    quality: String,
    dest_dir: String,
}

fn built_in_presets() -> Vec<QuickPreset> {
    vec![
        QuickPreset {
            name: "Best Video (MP4 1080p)  -> Videos/".to_string(),
            is_video: true,
            format: "MP4".to_string(),
            quality: "1080p".to_string(),
            dest_dir: "~/Downloads/Siphonix/Videos".to_string(),
        },
        QuickPreset {
            name: "Best Music (MP3 320k)   -> Music/".to_string(),
            is_video: false,
            format: "MP3".to_string(),
            quality: "320k".to_string(),
            dest_dir: "~/Downloads/Siphonix/Music".to_string(),
        },
        QuickPreset {
            name: "Lossless Audio (FLAC)   -> Music/".to_string(),
            is_video: false,
            format: "FLAC".to_string(),
            quality: "best".to_string(),
            dest_dir: "~/Downloads/Siphonix/Music".to_string(),
        },
        QuickPreset {
            name: "4K Archive (MP4 2160p)  -> Videos/".to_string(),
            is_video: true,
            format: "MP4".to_string(),
            quality: "2160p".to_string(),
            dest_dir: "~/Downloads/Siphonix/Videos".to_string(),
        },
    ]
}

fn sanitize_folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "Playlist".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn parse_playlist_selection(input: &str, total: usize) -> Vec<usize> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("all") {
        return (1..=total).collect();
    }
    if trimmed.eq_ignore_ascii_case("cancel") || trimmed.eq_ignore_ascii_case("c") {
        return Vec::new();
    }

    let mut chosen = Vec::new();
    let mut seen = HashSet::new();

    for part in trimmed.split([',', ' ']) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Some((a, b)) = p.split_once('-') {
            if let (Ok(start), Ok(end)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                let lo = start.max(1).min(total);
                let hi = end.max(1).min(total);
                if lo <= hi {
                    for i in lo..=hi {
                        if seen.insert(i) {
                            chosen.push(i);
                        }
                    }
                }
            }
        } else if let Ok(idx) = p.parse::<usize>() {
            if idx >= 1 && idx <= total && seen.insert(idx) {
                chosen.push(idx);
            }
        }
    }

    chosen
}

fn build_download_options(
    preset: &QuickPreset,
    dest_path: &str,
    include_subs: bool,
    clip_range: Option<String>,
) -> DownloadOptions {
    let mode_str = if preset.is_video { "video" } else { "audio" };
    DownloadOptions {
        media_mode: mode_str.to_string(),
        video: VideoOptions {
            resolution: if preset.is_video {
                preset.quality.clone()
            } else {
                "1080p".to_string()
            },
            ..Default::default()
        },
        audio: AudioOptions {
            format: if !preset.is_video {
                preset.format.to_lowercase()
            } else {
                "mp3".to_string()
            },
            quality: if !preset.is_video {
                preset.quality.clone()
            } else {
                "320k".to_string()
            },
            ..Default::default()
        },
        output: OutputOptions {
            destination_path: dest_path.to_string(),
            container: preset.format.to_lowercase(),
            ..Default::default()
        },
        metadata: MetadataOptions {
            embed_metadata: true,
            embed_thumbnail: true,
            ..Default::default()
        },
        subtitles: SubtitleOptions {
            enabled: include_subs && preset.is_video,
            languages: vec!["en".to_string()],
            format: "srt".to_string(),
            embed_in_video: include_subs && preset.is_video,
        },
        expert: ExpertOptions {
            format_sort_strategy: "resolution_first".to_string(),
            clip_range,
        },
        ..Default::default()
    }
}

async fn load_saved_default_preset(db: &DbRepository) -> Option<QuickPreset> {
    let presets = db.get_presets().await.ok()?;
    let default = presets
        .iter()
        .find(|p| p.is_default == 1)
        .or_else(|| presets.first())?;
    let opts: DownloadOptions = serde_json::from_str(&default.options_json).ok()?;
    let is_video = opts.media_mode != "audio";
    let format = if is_video {
        opts.output.container.to_uppercase()
    } else {
        opts.audio.format.to_uppercase()
    };
    let quality = if is_video {
        opts.video.resolution
    } else {
        opts.audio.quality
    };
    let dest_dir = if opts.output.destination_path.trim().is_empty() {
        if is_video {
            "~/Downloads/Siphonix/Videos".to_string()
        } else {
            "~/Downloads/Siphonix/Music".to_string()
        }
    } else {
        opts.output.destination_path
    };

    Some(QuickPreset {
        name: format!("Saved Default: {} ({} {})", default.name, format, quality),
        is_video,
        format,
        quality,
        dest_dir,
    })
}

async fn save_default_preset(db: &DbRepository, preset: &QuickPreset) {
    let opts = build_download_options(preset, &preset.dest_dir, false, None);
    let Ok(options_json) = serde_json::to_string(&opts) else {
        return;
    };
    let now = Utc::now().to_rfc3339();
    let db_preset = DbPreset {
        id: "preset_default_quick".to_string(),
        name: "My Default".to_string(),
        description: Some("User's saved 1-click download preset".to_string()),
        is_default: 1,
        options_json,
        created_at: now.clone(),
        updated_at: now,
    };
    let _ = db.insert_preset(&db_preset).await;
    let _ = db.set_default_preset(&db_preset.id).await;
}

async fn choose_preset_or_custom(
    db: &DbRepository,
    title_hint: &str,
) -> (QuickPreset, String, bool, Option<String>) {
    let mut presets = Vec::new();
    if let Some(saved) = load_saved_default_preset(db).await {
        presets.push(saved);
    }
    presets.extend(built_in_presets());

    let mut labels: Vec<String> = presets.iter().map(|p| p.name.clone()).collect();
    labels.push("Custom (choose format, quality, folder, subtitles, clip)".to_string());
    let label_refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();

    let idx = prompt_numbered_choice(
        &format!("Download Preset for {}:", truncate_str(title_hint, 36)),
        &label_refs,
        0,
    );

    if idx < presets.len() {
        let preset = presets[idx].clone();
        let expanded_dest = CommandBuilder::expand_tilde(&preset.dest_dir);
        let _ = std::fs::create_dir_all(&expanded_dest);
        return (preset, expanded_dest, false, None);
    }

    // Custom configuration flow
    let format_options = [
        "MP4 Video  (Universal / QuickTime / Apple / Windows)",
        "MP3 Audio  (Universal / Best for Music & Podcasts)",
        "MKV Video  (High Fidelity / Preserves all tracks & subtitles)",
        "FLAC Audio (Lossless Studio Audio Quality)",
        "M4A Audio  (Apple AAC High Efficiency)",
    ];
    let fmt_idx = prompt_numbered_choice("Select Download Format:", &format_options, 0);
    let (is_video, format_name) = match fmt_idx {
        0 => (true, "MP4"),
        1 => (false, "MP3"),
        2 => (true, "MKV"),
        3 => (false, "FLAC"),
        _ => (false, "M4A"),
    };

    let quality_name = if is_video {
        let video_qualities = [
            "Best Available",
            "4K  (2160p Ultra HD)",
            "2K  (1440p Quad HD)",
            "1080p (Full HD)",
            "720p  (HD)",
            "480p  (Standard)",
            "360p  (Low)",
        ];
        let q_idx = prompt_numbered_choice("Select Video Quality:", &video_qualities, 3);
        match q_idx {
            0 => "best",
            1 => "2160p",
            2 => "1440p",
            3 => "1080p",
            4 => "720p",
            5 => "480p",
            _ => "360p",
        }
    } else if format_name == "FLAC" {
        "best"
    } else {
        let audio_qualities = [
            "320 kbps (High Quality)",
            "256 kbps (Very Good)",
            "192 kbps (Standard)",
            "128 kbps (Compact)",
            "Best VBR (Auto Variable Bitrate)",
        ];
        let q_idx = prompt_numbered_choice("Select Audio Bitrate:", &audio_qualities, 0);
        match q_idx {
            0 => "320k",
            1 => "256k",
            2 => "192k",
            3 => "128k",
            _ => "0",
        }
    };

    let default_dest = if is_video {
        "~/Downloads/Siphonix/Videos"
    } else {
        "~/Downloads/Siphonix/Music"
    };
    let chosen_dest = Text::new("  Download Destination Folder:")
        .with_default(default_dest)
        .prompt()
        .unwrap_or_else(|_| default_dest.to_string());
    let expanded_dest = CommandBuilder::expand_tilde(&chosen_dest);
    let _ = std::fs::create_dir_all(&expanded_dest);

    let include_subs = if is_video {
        Text::new("  Include English subtitles? [y/N]:")
            .with_default("N")
            .prompt()
            .map(|s| s.trim().eq_ignore_ascii_case("y"))
            .unwrap_or(false)
    } else {
        false
    };

    let clip_input =
        Text::new("  Optional clip range (e.g. 00:01:00-00:02:30, or Enter for full):")
            .with_placeholder("00:00:30-00:01:45")
            .prompt()
            .unwrap_or_default();
    let clip_range = {
        let trimmed = clip_input.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    };

    let preset = QuickPreset {
        name: format!("Custom ({} {})", format_name, quality_name),
        is_video,
        format: format_name.to_string(),
        quality: quality_name.to_string(),
        dest_dir: chosen_dest,
    };

    let remember = Text::new("  Save as your default 1-click preset? [y/N]:")
        .with_default("N")
        .prompt()
        .map(|s| s.trim().eq_ignore_ascii_case("y"))
        .unwrap_or(false);
    if remember {
        save_default_preset(db, &preset).await;
    }

    (preset, expanded_dest, include_subs, clip_range)
}

async fn run_batch_paste_flow(engine: &EnginePaths, db: Arc<DbRepository>, allow_any_site: bool) {
    clear_screen();
    print_banner();

    println!(
        "  {}",
        "Batch Download — Paste Links One-by-One".white().bold()
    );
    println!(
        "  {}\n",
        "Paste a link and press Enter. Press Enter on a blank line when done. ('u' = undo, 'c' = cancel)"
            .bright_black()
    );

    let mut urls: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    loop {
        let prompt = format!("  Link #{} (Enter when done):", urls.len() + 1);
        let input = match Text::new(&prompt).prompt() {
            Ok(s) => s.trim().to_string(),
            Err(_) => return,
        };

        if input.is_empty() || input.eq_ignore_ascii_case("done") {
            break;
        }
        if input.eq_ignore_ascii_case("c") || input.eq_ignore_ascii_case("cancel") {
            println!("\n  {}\n", "Batch cancelled.".yellow());
            let _ = Text::new("  Press Enter to return to main menu...").prompt();
            return;
        }
        if input.eq_ignore_ascii_case("u") || input.eq_ignore_ascii_case("undo") {
            if let Some(removed) = urls.pop() {
                seen.remove(&removed);
                println!(
                    "    {} Removed: {}",
                    "↩".yellow(),
                    truncate_str(&removed, 55)
                );
            } else {
                println!("    {}", "Nothing to undo.".bright_black());
            }
            continue;
        }

        // Also gracefully handle multiple space/comma/newline-separated links pasted at once
        for candidate in split_pasted_urls(&input) {
            let val = validate_url_with_mode(&candidate, allow_any_site);
            if !val.valid {
                println!(
                    "    {} Skipped invalid link: {}",
                    "!".yellow(),
                    truncate_str(&candidate, 45)
                );
                continue;
            }
            if !seen.insert(candidate.clone()) {
                println!(
                    "    {} Already in batch: {}",
                    "•".bright_black(),
                    truncate_str(&candidate, 45)
                );
                continue;
            }
            urls.push(candidate.clone());
            println!(
                "    {} Added ({} queued): {}",
                "✓".green().bold(),
                urls.len(),
                truncate_str(&candidate, 48).cyan()
            );
        }
    }

    if urls.is_empty() {
        println!("\n  {}\n", "No links added.".bright_black());
        let _ = Text::new("  Press Enter to return to main menu...").prompt();
        return;
    }

    clear_screen();
    print_banner();
    println!(
        "  {} ({} links queued)\n",
        "Batch Ready".green().bold(),
        urls.len()
    );
    for (i, u) in urls.iter().enumerate() {
        println!("   {}. {}", (i + 1).to_string().cyan(), truncate_str(u, 60));
    }
    println!();

    let (preset, expanded_dest, include_subs, clip_range) =
        choose_preset_or_custom(&db, &format!("{} links", urls.len())).await;

    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let total = urls.len();

    for (idx, url) in urls.iter().enumerate() {
        println!(
            "\n  {} [{}/{}] {}",
            "Downloading".cyan().bold(),
            idx + 1,
            total,
            truncate_str(url, 55).white()
        );

        let title = inspect_url(url, engine)
            .await
            .map(|i| i.title)
            .unwrap_or_else(|_| format!("Media {}", idx + 1));

        let val = validate_url_with_mode(url, allow_any_site);
        let opts =
            build_download_options(&preset, &expanded_dest, include_subs, clip_range.clone());
        let job_id = format!("batch_{}_{}", Utc::now().timestamp_millis(), idx + 1);
        let mode_str = if preset.is_video { "video" } else { "audio" };

        let ok = execute_download_job(WizardJobConfig {
            job_id: &job_id,
            url,
            title: &title,
            mode: mode_str,
            format: &preset.format,
            quality: &preset.quality,
            dest_path: &expanded_dest,
            source_video_id: val.video_id.clone(),
            opts,
            engine,
            db: db.clone(),
        })
        .await
        .is_some();

        if ok {
            succeeded += 1;
        } else {
            failed += 1;
        }
    }

    send_notification(
        "Siphonix Batch Complete",
        &format!("{} downloaded, {} failed", succeeded, failed),
    );

    println!(
        "\n  {} Batch finished: {} succeeded, {} failed.\n",
        "✓".green().bold(),
        succeeded.to_string().green().bold(),
        if failed > 0 {
            failed.to_string().red().bold()
        } else {
            failed.to_string().bright_black()
        }
    );

    let after = [
        "Open batch folder in Finder / Explorer",
        "Return to main menu",
    ];
    if prompt_numbered_choice("Next:", &after, 0) == 0 {
        let _ = opener::open(Path::new(&expanded_dest));
    }
}

async fn run_playlist_flow(url: &str, engine: &EnginePaths, db: Arc<DbRepository>) {
    let spinner = ProgressBar::new_spinner();
    spinner.set_message("Inspecting playlist entries...");
    spinner.enable_steady_tick(std::time::Duration::from_millis(80));

    let inspector = PlaylistInspector::new();
    let playlist = match inspector.inspect_playlist("cli_pl", url, engine).await {
        Ok(p) => {
            spinner.finish_and_clear();
            p
        }
        Err(e) => {
            spinner.finish_and_clear();
            eprintln!(
                "\n  {} Failed to inspect playlist: {}\n",
                "Error:".red().bold(),
                e
            );
            let _ = Text::new("  Press Enter to continue...").prompt();
            return;
        }
    };

    clear_screen();
    print_banner();
    println!(
        "  {} {} ({} videos)\n",
        "Playlist:".cyan().bold(),
        truncate_str(&playlist.title, 48).white().bold(),
        playlist.entries.len()
    );

    for entry in playlist.entries.iter().take(30) {
        let dur = entry
            .duration
            .map(|d| format!("{}m {:02}s", d / 60, d % 60))
            .unwrap_or_else(|| "--:--".to_string());
        println!(
            "   {:>2}. {} {}",
            entry.index.to_string().cyan(),
            truncate_str(&entry.title, 48),
            dur.bright_black()
        );
    }
    if playlist.entries.len() > 30 {
        println!("   ... and {} more videos", playlist.entries.len() - 30);
    }
    println!();

    let selection_input = Text::new("  Which videos? ('all', e.g. '1-5', '1,3,7', or 'cancel'):")
        .with_default("all")
        .prompt()
        .unwrap_or_else(|_| "cancel".to_string());

    let indices = parse_playlist_selection(&selection_input, playlist.entries.len());
    if indices.is_empty() {
        println!("\n  {}\n", "Playlist cancelled.".yellow());
        let _ = Text::new("  Press Enter to continue...").prompt();
        return;
    }

    let (preset, base_dest, include_subs, clip_range) =
        choose_preset_or_custom(&db, &playlist.title).await;
    let playlist_dir = PathBuf::from(&base_dest).join(sanitize_folder_name(&playlist.title));
    let _ = std::fs::create_dir_all(&playlist_dir);
    let playlist_dest = playlist_dir.to_string_lossy().to_string();

    let mut succeeded = 0usize;
    let mut failed = 0usize;

    for (pos, idx) in indices.iter().enumerate() {
        let Some(entry) = playlist.entries.get(idx - 1) else {
            continue;
        };
        println!(
            "\n  {} [{}/{}] {}",
            "Downloading".cyan().bold(),
            pos + 1,
            indices.len(),
            truncate_str(&entry.title, 52).white()
        );

        let opts =
            build_download_options(&preset, &playlist_dest, include_subs, clip_range.clone());
        let job_id = format!("pl_{}_{}", Utc::now().timestamp_millis(), entry.index);
        let mode_str = if preset.is_video { "video" } else { "audio" };

        let ok = execute_download_job(WizardJobConfig {
            job_id: &job_id,
            url: &entry.url,
            title: &entry.title,
            mode: mode_str,
            format: &preset.format,
            quality: &preset.quality,
            dest_path: &playlist_dest,
            source_video_id: Some(entry.id.clone()),
            opts,
            engine,
            db: db.clone(),
        })
        .await
        .is_some();

        if ok {
            succeeded += 1;
        } else {
            failed += 1;
        }
    }

    send_notification(
        "Siphonix Playlist Complete",
        &format!(
            "{}: {} done, {} failed",
            truncate_str(&playlist.title, 28),
            succeeded,
            failed
        ),
    );

    println!(
        "\n  {} Playlist finished: {} succeeded, {} failed.\n  Saved to: {}\n",
        "✓".green().bold(),
        succeeded.to_string().green().bold(),
        if failed > 0 {
            failed.to_string().red().bold()
        } else {
            failed.to_string().bright_black()
        },
        playlist_dest.cyan()
    );

    let after = [
        "Open playlist folder in Finder / Explorer",
        "Return to main menu",
    ];
    if prompt_numbered_choice("Next:", &after, 0) == 0 {
        let _ = opener::open(&playlist_dir);
    }
}

pub async fn run_interactive_wizard(db: Arc<DbRepository>, allow_any_site: bool) {
    let engine = match EngineDetector::detect() {
        Ok(e) => e,
        Err(err) => {
            clear_screen();
            print_banner();
            eprintln!("{} {}\n", "Error:".red().bold(), err);
            eprintln!("Please ensure yt-dlp and ffmpeg are installed on your PATH.");
            eprintln!("macOS:   brew install yt-dlp ffmpeg");
            eprintln!("Windows: winget install yt-dlp Gyan.FFmpeg\n");
            return;
        }
    };

    loop {
        clear_screen();
        print_banner();

        let clipboard_hit = detect_clipboard_url(allow_any_site);
        if let Some((ref clip_url, _)) = clipboard_hit {
            println!(
                "  {} {}",
                "Copied link detected:".green().bold(),
                truncate_str(clip_url, 52).cyan()
            );
            println!(
                "   {} Download this copied link now (just press Enter!)\n",
                "[0]".green().bold()
            );
        }

        println!("  {}", "Main Menu:".white().bold());
        println!(
            "   {} Paste / Enter Video or Playlist URL",
            "[1]".green().bold()
        );
        println!(
            "   {} Batch Download (Paste Multiple Links One-by-One)",
            "[2]".green().bold()
        );
        println!("   {} View / Search Download History", "[3]".cyan().bold());
        println!("   {} System & Engine Diagnostics", "[4]".cyan().bold());
        println!(
            "   {} Check for Updates (Siphonix & yt-dlp)",
            "[5]".cyan().bold()
        );
        println!("   {} Exit Siphonix\n", "[6]".bright_black());

        let default_prompt = if clipboard_hit.is_some() { "0" } else { "" };
        let url_or_opt = match Text::new("  Enter URL or Option [0-6]:")
            .with_placeholder("Paste a link or type 1-6")
            .with_default(default_prompt)
            .prompt()
        {
            Ok(u) => u.trim().to_string(),
            Err(_) => break,
        };

        if url_or_opt.is_empty() {
            continue;
        }

        if url_or_opt == "6"
            || url_or_opt.eq_ignore_ascii_case("exit")
            || url_or_opt.eq_ignore_ascii_case("q")
        {
            println!(
                "\n  {}\n",
                "Thank you for using Siphonix. Goodbye!".cyan().bold()
            );
            break;
        }

        if url_or_opt == "2" || url_or_opt.eq_ignore_ascii_case("batch") {
            run_batch_paste_flow(&engine, db.clone(), allow_any_site).await;
            continue;
        }

        if url_or_opt == "3"
            || url_or_opt.eq_ignore_ascii_case("history")
            || url_or_opt.eq_ignore_ascii_case("h")
        {
            clear_screen();
            print_banner();
            run_history(db.clone()).await;
            let _ = Text::new("  Press Enter to return to main menu...").prompt();
            continue;
        }

        if url_or_opt == "4"
            || url_or_opt.eq_ignore_ascii_case("diagnostics")
            || url_or_opt.eq_ignore_ascii_case("d")
        {
            clear_screen();
            print_banner();
            run_diagnostics().await;
            let _ = Text::new("  Press Enter to return to main menu...").prompt();
            continue;
        }

        if url_or_opt == "5" || url_or_opt.eq_ignore_ascii_case("update") {
            clear_screen();
            print_banner();
            run_update_check().await;
            let _ = Text::new("  Press Enter to return to main menu...").prompt();
            continue;
        }

        let target_url = if url_or_opt == "0" {
            if let Some((clip_url, _)) = clipboard_hit {
                clip_url
            } else {
                continue;
            }
        } else if url_or_opt == "1" {
            match Text::new("  Paste URL:")
                .with_placeholder("https://www.youtube.com/watch?v=...")
                .prompt()
            {
                Ok(u) => u.trim().to_string(),
                Err(_) => continue,
            }
        } else {
            url_or_opt
        };

        if target_url.is_empty() {
            continue;
        }

        let val = validate_url_with_mode(&target_url, allow_any_site);
        if !val.valid {
            eprintln!("\n  {} {}\n", "Invalid URL:".red().bold(), val.message);
            let _ = Text::new("  Press Enter to continue...").prompt();
            continue;
        }

        // Duplicate download detection for YouTube videos
        if let Some(ref vid) = val.video_id {
            let lib_svc = LibraryService::new(db.clone());
            if let Ok(Some(existing)) = lib_svc.find_existing_by_video_id(vid).await {
                println!(
                    "\n  {} Already downloaded: {}",
                    "!".yellow().bold(),
                    existing.title.white().bold()
                );
                println!("    Saved at: {}\n", existing.file_path.cyan());
                let dup_opts = [
                    "Open existing file",
                    "Show existing file in Finder / Explorer",
                    "Download again anyway",
                    "Cancel",
                ];
                match prompt_numbered_choice("What would you like to do?", &dup_opts, 0) {
                    0 => {
                        let _ = lib_svc.open_item(&existing.id).await;
                        continue;
                    }
                    1 => {
                        let _ = lib_svc.reveal_item(&existing.id).await;
                        continue;
                    }
                    2 => {}
                    _ => continue,
                }
            }
        }

        // Playlist handling
        if val.url_type == UrlType::PLAYLIST {
            run_playlist_flow(&target_url, &engine, db.clone()).await;
            continue;
        }
        if val.url_type == UrlType::VIDEO_WITH_PLAYLIST {
            let pl_choice = [
                "Download just this single video",
                "Inspect & download the whole playlist",
            ];
            if prompt_numbered_choice("This link is part of a playlist:", &pl_choice, 0) == 1 {
                run_playlist_flow(&target_url, &engine, db.clone()).await;
                continue;
            }
        }

        let spinner = ProgressBar::new_spinner();
        let spinner_style = ProgressStyle::default_spinner()
            .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏")
            .template("  {spinner:.cyan} {msg}")
            .unwrap_or_else(|_| ProgressStyle::default_spinner());
        spinner.set_style(spinner_style);
        spinner.set_message("Inspecting media metadata...");
        spinner.enable_steady_tick(std::time::Duration::from_millis(80));

        let info = match inspect_url(&target_url, &engine).await {
            Ok(i) => {
                spinner.finish_and_clear();
                i
            }
            Err(e) => {
                spinner.finish_and_clear();
                eprintln!(
                    "\n  {} Failed to inspect URL: {}\n",
                    "Error:".red().bold(),
                    e
                );
                let _ = Text::new("  Press Enter to continue...").prompt();
                continue;
            }
        };

        let duration_str = info
            .duration
            .map(|d| format!("{}m {:02}s", d / 60, d % 60))
            .unwrap_or_else(|| "Unknown".to_string());

        clear_screen();
        print_banner();

        println!(
            "  {}",
            "┌─────────────────────────────────────────────────────────────┐".cyan()
        );
        println!(
            "  │  {} {}",
            "Title:   ".bright_black(),
            truncate_str(&info.title, 47).white().bold()
        );
        println!(
            "  │  {} {}",
            "Uploader:".bright_black(),
            truncate_str(info.uploader.as_deref().unwrap_or("Unknown"), 47).cyan()
        );
        println!(
            "  │  {} {}",
            "Duration:".bright_black(),
            duration_str.yellow()
        );
        println!(
            "  {}",
            "└─────────────────────────────────────────────────────────────┘\n".cyan()
        );

        let (preset, expanded_dest, include_subs, clip_range) =
            choose_preset_or_custom(&db, &info.title).await;

        clear_screen();
        print_banner();

        println!(
            "{}",
            "  ═════════════════════════════════════════════════════════════".bright_black()
        );
        println!("  {}", "Siphonix Download Status & Progress".white().bold());
        println!(
            "{}",
            "  ═════════════════════════════════════════════════════════════".bright_black()
        );
        println!(
            "    {}    {}",
            "Media:   ".bright_black(),
            truncate_str(&info.title, 48).white().bold()
        );
        println!(
            "    {}   {} ({})",
            "Format:  ".bright_black(),
            preset.format.yellow().bold(),
            preset.quality.cyan()
        );
        println!(
            "    {}  {}",
            "Save To: ".bright_black(),
            expanded_dest.cyan()
        );
        println!(
            "{}",
            "  ═════════════════════════════════════════════════════════════\n".bright_black()
        );

        let job_id = format!("job_{}", Utc::now().timestamp_millis());
        let mode_str = if preset.is_video { "video" } else { "audio" };
        let opts = build_download_options(&preset, &expanded_dest, include_subs, clip_range);

        let saved_file = execute_download_job(WizardJobConfig {
            job_id: &job_id,
            url: &target_url,
            title: &info.title,
            mode: mode_str,
            format: &preset.format,
            quality: &preset.quality,
            dest_path: &expanded_dest,
            source_video_id: val.video_id.clone(),
            opts,
            engine: &engine,
            db: db.clone(),
        })
        .await;

        if let Some(ref path_str) = saved_file {
            send_notification("Siphonix Download Complete", &truncate_str(&info.title, 48));

            println!();
            let follow_up_options = [
                "Open / Play file now",
                "Show file in Finder / Explorer",
                "Download another video / audio file",
                "View Download History",
                "Exit Siphonix",
            ];

            let act_idx =
                prompt_numbered_choice("What would you like to do next?", &follow_up_options, 2);
            match act_idx {
                0 => {
                    let _ = opener::open(Path::new(path_str));
                    continue;
                }
                1 => {
                    #[cfg(target_os = "macos")]
                    {
                        let _ = std::process::Command::new("open")
                            .args(["-R", path_str])
                            .status();
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = opener::open(Path::new(&expanded_dest));
                    }
                    continue;
                }
                2 => continue,
                3 => {
                    clear_screen();
                    print_banner();
                    run_history(db.clone()).await;
                    let _ = Text::new("  Press Enter to return to main menu...").prompt();
                    continue;
                }
                _ => {
                    println!(
                        "\n  {}\n",
                        "Thank you for using Siphonix. Goodbye!".cyan().bold()
                    );
                    break;
                }
            }
        } else {
            let _ = Text::new("  Press Enter to return to main menu...").prompt();
        }
    }
}

struct WizardJobConfig<'a> {
    job_id: &'a str,
    url: &'a str,
    title: &'a str,
    mode: &'a str,
    format: &'a str,
    quality: &'a str,
    dest_path: &'a str,
    source_video_id: Option<String>,
    opts: DownloadOptions,
    engine: &'a EnginePaths,
    db: Arc<DbRepository>,
}

async fn execute_download_job(config: WizardJobConfig<'_>) -> Option<String> {
    let request = DownloadRequest {
        url: config.url.to_string(),
        media_mode: config.mode.to_string(),
        audio_format: if config.mode == "audio" {
            Some(config.format.to_string())
        } else {
            None
        },
        audio_quality: if config.mode == "audio" {
            Some(config.quality.to_string())
        } else {
            None
        },
        video_format: if config.mode == "video" {
            Some(config.format.to_string())
        } else {
            None
        },
        video_quality: if config.mode == "video" {
            Some(config.quality.to_string())
        } else {
            None
        },
        destination_path: config.dest_path.to_string(),
        options: Some(config.opts.clone()),
    };

    let (binary, cli_args) =
        CommandBuilder::build(&request, &config.engine.yt_dlp, Some(&config.engine.ffmpeg));

    let pb = ProgressBar::new(100);
    let pb_style = ProgressStyle::default_bar()
        .template("  {bar:35.cyan/blue} {percent:>3}% | {msg}")
        .unwrap_or_else(|_| ProgressStyle::default_bar())
        .progress_chars("━╸─");
    pb.set_style(pb_style);
    pb.set_message("Starting download stream...");

    let start_time = Instant::now();

    let mut cmd = Command::new(&binary);
    cmd.args(&cli_args);
    cmd.env("PYTHONUNBUFFERED", "1");
    cmd.kill_on_drop(true);
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            pb.finish_and_clear();
            eprintln!(
                "\n{} Failed to spawn yt-dlp: {}\n",
                "Download Failed:".red().bold(),
                e
            );
            return None;
        }
    };

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            pb.finish_and_clear();
            eprintln!("\n{} Failed to capture stdout\n", "Error:".red().bold());
            return None;
        }
    };
    let stderr = match child.stderr.take() {
        Some(s) => s,
        None => {
            pb.finish_and_clear();
            eprintln!("\n{} Failed to capture stderr\n", "Error:".red().bold());
            return None;
        }
    };

    let pb_clone = pb.clone();
    let j_id_copy = config.job_id.to_string();
    let monitor_handle = tokio::spawn(async move {
        let mut stdout_reader = BufReader::new(stdout).lines();
        let mut stderr_reader = BufReader::new(stderr).lines();
        let mut captured_filepath: Option<String> = None;
        let mut stderr_buf = Vec::new();
        let mut stdout_done = false;
        let mut stderr_done = false;

        while !stdout_done || !stderr_done {
            tokio::select! {
                line_res = stdout_reader.next_line(), if !stdout_done => {
                    match line_res {
                        Ok(Some(line)) => {
                            if let Some(path) = OutputParser::extract_filepath(&line) {
                                captured_filepath = Some(path);
                            }
                            if let Some(update) = OutputParser::parse_line(&j_id_copy, &line) {
                                pb_clone.set_position(update.progress as u64);
                                let speed_str = update.speed.unwrap_or_else(|| "-- MB/s".to_string());
                                let eta_str = update.eta.unwrap_or_else(|| "--:--".to_string());
                                pb_clone.set_message(format!("{} | ETA: {}", speed_str, eta_str));
                            } else if line.contains("[Merger]") || line.contains("[ExtractAudio]") {
                                pb_clone.set_message("Processing & multiplexing container...");
                            } else if line.contains("[ThumbnailsConvertor]") || line.contains("[Metadata]") {
                                pb_clone.set_message("Embedding artwork & metadata tags...");
                            }
                        }
                        Ok(None) | Err(_) => { stdout_done = true; }
                    }
                }
                line_res = stderr_reader.next_line(), if !stderr_done => {
                    match line_res {
                        Ok(Some(line)) => {
                            if let Some(path) = OutputParser::extract_filepath(&line) {
                                captured_filepath = Some(path);
                            }
                            if let Some(update) = OutputParser::parse_line(&j_id_copy, &line) {
                                pb_clone.set_position(update.progress as u64);
                                let speed_str = update.speed.unwrap_or_else(|| "-- MB/s".to_string());
                                let eta_str = update.eta.unwrap_or_else(|| "--:--".to_string());
                                pb_clone.set_message(format!("{} | ETA: {}", speed_str, eta_str));
                            } else if line.contains("[Merger]") || line.contains("[ExtractAudio]") {
                                pb_clone.set_message("Processing & multiplexing container...");
                            } else if line.contains("[ThumbnailsConvertor]") || line.contains("[Metadata]") {
                                pb_clone.set_message("Embedding artwork & metadata tags...");
                            } else {
                                stderr_buf.push(line);
                            }
                        }
                        Ok(None) | Err(_) => { stderr_done = true; }
                    }
                }
            }
        }

        (captured_filepath, stderr_buf)
    });

    let status = tokio::select! {
        res = child.wait() => res,
        _ = tokio::signal::ctrl_c() => {
            pb.finish_and_clear();
            let _ = child.start_kill();
            DownloadManager::cleanup_partial_files(Path::new(config.dest_path), "");
            println!("\n{} Download cancelled cleanly.\n", "Cancelled:".yellow().bold());
            return None;
        }
    };

    let (captured_filepath, stderr_buf) = monitor_handle.await.unwrap_or((None, Vec::new()));
    pb.finish_and_clear();
    let elapsed_secs = start_time.elapsed().as_secs_f64();

    match status {
        Ok(s) if s.success() => {
            let path_str = captured_filepath?;
            let p = Path::new(&path_str);
            let file_size_bytes = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let size_mb = (file_size_bytes as f64) / (1024.0 * 1024.0);

            println!(
                "{}",
                "  ╔═════════════════════════════════════════════════════════════╗".green()
            );
            println!("  ║  {}", "Download Completed Successfully!".green().bold());
            println!(
                "{}",
                "  ╠═════════════════════════════════════════════════════════════╣".green()
            );
            println!(
                "  ║  {} {}",
                "File:   ".bright_black(),
                truncate_str(&p.file_name().unwrap_or_default().to_string_lossy(), 46)
                    .white()
                    .bold()
            );
            println!(
                "  ║  {} {}",
                "Saved:  ".bright_black(),
                truncate_str(&p.display().to_string(), 46).cyan()
            );
            println!(
                "  ║  {} {:.2} MB • {} {:.1}s",
                "Size:   ".bright_black(),
                size_mb,
                "Elapsed:".bright_black(),
                elapsed_secs
            );
            println!(
                "{}",
                "  ╚═════════════════════════════════════════════════════════════╝".green()
            );

            let download_job = DownloadJob {
                id: config.job_id.to_string(),
                url: config.url.to_string(),
                title: config.title.to_string(),
                thumbnail_url: None,
                media_mode: config.mode.to_string(),
                format: config.format.to_string(),
                quality: config.quality.to_string(),
                destination_path: config.dest_path.to_string(),
                state: JobState::COMPLETED,
                progress: 100.0,
                download_speed: None,
                eta: None,
                file_size: Some(format!("{:.2} MB", size_mb)),
                error_message: None,
                last_error_category: None,
                retry_count: 0,
                max_retries: 5,
                next_retry_at: None,
                created_at: Utc::now(),
                started_at: Some(Utc::now()),
                completed_at: Some(Utc::now()),
                source_video_id: config.source_video_id,
                source_playlist_id: None,
                source_playlist_title: None,
                playlist_entry_index: None,
                options: config.opts,
            };

            let _ = config.db.insert_job(&download_job.to_db_job()).await;
            let lib_svc = LibraryService::new(config.db);
            let _ = lib_svc
                .register_completed_job(&download_job, Some(&path_str))
                .await;

            Some(path_str)
        }
        Ok(_) => {
            let stderr_text = stderr_buf.join("\n");
            let classified = EngineError::classify_from_stderr(&stderr_text);
            DownloadManager::cleanup_partial_files(Path::new(config.dest_path), "");
            eprintln!(
                "\n{} {}\n",
                "Download Failed:".red().bold(),
                classified.user_friendly_message()
            );
            None
        }
        Err(e) => {
            DownloadManager::cleanup_partial_files(Path::new(config.dest_path), "");
            eprintln!(
                "\n{} Failed to wait on child process: {}\n",
                "Download Failed:".red().bold(),
                e
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_playlist_selection_all_and_ranges() {
        assert_eq!(parse_playlist_selection("all", 4), vec![1, 2, 3, 4]);
        assert_eq!(parse_playlist_selection("", 3), vec![1, 2, 3]);
        assert_eq!(parse_playlist_selection("1-3,5,3", 6), vec![1, 2, 3, 5]);
        assert!(parse_playlist_selection("cancel", 5).is_empty());
    }

    #[test]
    fn test_sanitize_folder_name() {
        assert_eq!(
            sanitize_folder_name("My/Cool:Playlist*"),
            "My_Cool_Playlist_"
        );
        assert_eq!(sanitize_folder_name("   ...  "), "Playlist");
    }
}
