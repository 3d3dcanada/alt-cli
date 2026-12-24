//! Pictures in a message: `@shot.png`, a file dropped on the window, or the one
//! in the clipboard. A source that takes pictures gets the picture itself.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

/// What all pictures of one message may weigh. Vendors refuse more.
pub const LIMIT: usize = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub mime: &'static str,
    pub data: Vec<u8>,
}
impl Picture {
    pub fn part(&self) -> Value {
        json!({"type":"image","mimeType":self.mime,"data":base64(&self.data)})
    }
    /// Stands for the picture in Alt's own engine and records. The engine drops
    /// pictures for models its catalogue does not know, and would store them; so
    /// Alt's relay puts the real one in on the way to the model.
    pub fn mark(&self) -> String {
        format!(
            "[picture {} {}]",
            self.mime,
            crate::project::digest(&self.data)
        )
    }
}

/// Put pictures where their marks are, in a chat request's messages. `native`
/// is Anthropic's own shape; the other is the one everybody else copies.
pub fn place_in(messages: &mut Value, pictures: &[Picture], native: bool) {
    let marks: Vec<_> = pictures.iter().map(|p| (p.mark(), p)).collect();
    let parts = |text: &mut String| {
        let mut found = Vec::new();
        for (mark, picture) in &marks {
            if !text.contains(mark.as_str()) {
                continue;
            }
            *text = text.replace(mark.as_str(), &format!("[picture {}]", found.len() + 1));
            let data = base64(&picture.data);
            found.push(if native {
                json!({"type":"image","source":{"type":"base64","media_type":picture.mime,"data":data}})
            } else {
                json!({"type":"image_url","image_url":{"url":format!("data:{};base64,{data}", picture.mime)}})
            });
        }
        found
    };
    for message in messages.as_array_mut().into_iter().flatten() {
        if message["role"] != "user" {
            continue;
        }
        match &mut message["content"] {
            Value::String(text) => {
                let mut content = parts(text);
                if !content.is_empty() {
                    content.push(json!({"type":"text","text":text}));
                    message["content"] = content.into();
                }
            }
            Value::Array(blocks) => {
                for at in (0..blocks.len()).rev() {
                    if let Some(Value::String(text)) = blocks[at].get_mut("text") {
                        let found = parts(text);
                        blocks.splice(at..at, found);
                    }
                }
            }
            _ => {}
        }
    }
}

fn kind(data: &[u8]) -> Option<&'static str> {
    match data {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}
fn looks_like(path: &str) -> bool {
    let end = path.rsplit('.').next().unwrap_or_default();
    path.contains('.')
        && ["png", "jpg", "jpeg", "gif", "webp"]
            .iter()
            .any(|e| end.eq_ignore_ascii_case(e))
}
fn place(name: &str, cwd: &Path) -> PathBuf {
    match (name.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => cwd.join(name),
    }
}

/// The picture files a message names with `@`, each once. A name with spaces
/// is written `@"like this.png"`.
pub fn named(text: &str, cwd: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for (at, _) in text.match_indices('@') {
        if text[..at]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace() && c != '(')
        {
            continue;
        }
        let rest = &text[at + 1..];
        let name = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().unwrap_or_default(),
            None => rest
                .split(char::is_whitespace)
                .next()
                .unwrap_or_default()
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')']),
        };
        if !looks_like(name) {
            continue;
        }
        let path = place(name, cwd);
        if path.is_file() && !found.contains(&path) {
            found.push(path);
        }
    }
    found
}

/// Read the pictures a message names. Says what is wrong before anything is sent.
pub fn load(text: &str, cwd: &Path) -> Result<Vec<Picture>> {
    let mut total = 0;
    named(text, cwd)
        .iter()
        .map(|path| {
            let name = path.display();
            let size = std::fs::metadata(path)
                .with_context(|| format!("Cannot open {name}"))?
                .len();
            total = (total as u64).saturating_add(size).min(usize::MAX as u64) as usize;
            ensure!(
                total <= LIMIT,
                "The pictures in this message are too big together ({:.1} MB; {} MB is the limit). Save {name} smaller, or as JPEG",
                total as f64 / 1_048_576.0,
                LIMIT / 1024 / 1024
            );
            let data = std::fs::read(path).with_context(|| format!("Cannot open {name}"))?;
            let mime = kind(&data).with_context(|| {
                format!("{name} is not a PNG, JPEG, GIF or WebP picture inside")
            })?;
            Ok(Picture { mime, data })
        })
        .collect()
}

/// How to write a picture's path in a message.
pub fn mention(path: &str) -> String {
    if path.contains(char::is_whitespace) {
        format!("@\"{path}\" ")
    } else {
        format!("@{path} ")
    }
}

/// A terminal pastes the path of a file that is dropped on it, in quotes or with
/// escaped spaces. This is the path when it is a picture.
pub fn dropped(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.len() > 4096 || text.contains('\n') {
        return None;
    }
    let path = match text
        .strip_prefix('\'')
        .and_then(|t| t.strip_suffix('\''))
        .or_else(|| text.strip_prefix('"').and_then(|t| t.strip_suffix('"')))
    {
        Some(quoted) => quoted.to_owned(),
        None => match reqwest::Url::parse(text) {
            Ok(url) if url.scheme() == "file" => url.to_file_path().ok()?.to_str()?.to_owned(),
            _ => text
                .replace("\\ ", " ")
                .replace("\\(", "(")
                .replace("\\)", ")"),
        },
    };
    (Path::new(&path).is_absolute() && looks_like(&path) && Path::new(&path).is_file())
        .then_some(path)
}

/// Save the picture in the clipboard among Alt's own files.
pub async fn from_clipboard(root: &Path) -> Result<PathBuf> {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let mut programs: Vec<(&str, &[&str])> = Vec::new();
    if set("WAYLAND_DISPLAY") {
        programs.push(("wl-paste", &["--no-newline", "--type", "image/png"]));
    }
    if set("DISPLAY") {
        programs.push((
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        ));
    }
    if cfg!(target_os = "macos") {
        programs.push(("pngpaste", &["-"]));
    }
    let another = "Save it as a file, then drop that file on this window or type @ and its path";
    ensure!(
        !programs.is_empty(),
        "This terminal has no clipboard Alt can read pictures from. {another}"
    );
    let mut missing = Vec::new();
    for (program, args) in &programs {
        let run = tokio::process::Command::new(program)
            .args(*args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = match tokio::time::timeout(Duration::from_secs(10), run).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(*program);
                continue;
            }
            _ => continue,
        };
        if kind(&output.stdout).is_some() {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            let path = root.join("pictures").join(format!("{stamp}.png"));
            crate::config::atomic_write(&path, &output.stdout)?;
            return Ok(path);
        }
    }
    ensure!(
        missing.len() < programs.len(),
        "Alt needs {} to read pictures from the clipboard. Install it, or: {another}",
        missing.join(" or ")
    );
    anyhow::bail!("There is no picture in the clipboard. {another}")
}

pub fn base64(bytes: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = u32::from(chunk[0]) << 16
            | u32::from(*chunk.get(1).unwrap_or(&0)) << 8
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                SET[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_names_its_pictures_with_an_at_sign() {
        let dir = tempfile::tempdir().unwrap();
        let png = b"\x89PNG\r\n\x1a\nrest";
        std::fs::write(dir.path().join("shot.png"), png).unwrap();
        std::fs::write(dir.path().join("my shot.JPG"), b"\xff\xd8\xff\xe0").unwrap();
        std::fs::write(dir.path().join("fake.png"), b"#!/bin/sh").unwrap();
        std::fs::write(dir.path().join("note.txt"), b"hello").unwrap();
        let cwd = dir.path();
        let count = |text: &str| named(text, cwd).len();
        assert_eq!(count("What is wrong in @shot.png?"), 1);
        assert_eq!(count("(@shot.png) and @\"my shot.JPG\", then @shot.png"), 2);
        for none in [
            "shot.png",
            "me@shot.png",
            "@note.txt",
            "make @new.png",
            "@",
            "@\"shot.png",
        ] {
            let expected = usize::from(none == "@\"shot.png");
            assert_eq!(count(none), expected, "{none}");
        }
        let found = load("@shot.png @\"my shot.JPG\"", cwd).unwrap();
        assert_eq!(
            found.iter().map(|p| p.mime).collect::<Vec<_>>(),
            ["image/png", "image/jpeg"]
        );
        assert_eq!(found[1].part()["data"], "/9j/4A==");
        assert!(
            load("@fake.png", cwd)
                .unwrap_err()
                .to_string()
                .contains("not a PNG")
        );
        std::fs::write(cwd.join("big.png"), vec![0; LIMIT + 1]).unwrap();
        assert!(
            load("@big.png", cwd)
                .unwrap_err()
                .to_string()
                .contains("too big")
        );
    }

    #[test]
    fn a_mark_becomes_the_picture_on_the_way_out() {
        let picture = Picture {
            mime: "image/png",
            data: b"\x89PNG".to_vec(),
        };
        let mark = picture.mark();
        let asked = format!("rules\n{mark}\nWhat is this?");
        let messages = json!([
            {"role":"system","content":mark},
            {"role":"user","content":asked},
            {"role":"tool","content":mark},
            {"role":"user","content":[{"type":"text","text":asked,"cache_control":{"type":"ephemeral"}}]},
        ]);
        let shown = "rules\n[picture 1]\nWhat is this?";
        let mut sent = messages.clone();
        place_in(&mut sent, std::slice::from_ref(&picture), false);
        assert_eq!(sent[0], messages[0]);
        assert_eq!(
            sent[2], messages[2],
            "a tool's output cannot call for a picture"
        );
        assert_eq!(
            sent[1]["content"],
            json!([{"type":"image_url","image_url":{"url":"data:image/png;base64,iVBORw=="}},{"type":"text","text":shown}])
        );
        let mut sent = messages.clone();
        place_in(&mut sent, &[picture], true);
        assert_eq!(
            sent[3]["content"],
            json!([{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw=="}},
                {"type":"text","text":shown,"cache_control":{"type":"ephemeral"}}])
        );
        let mut same = messages.clone();
        place_in(&mut same, &[], false);
        assert_eq!(same, messages);
    }

    #[test]
    fn a_dropped_picture_is_found_and_other_text_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("my shot.png");
        std::fs::write(&path, b"\x89PNG").unwrap();
        let path = path.to_str().unwrap();
        for form in [
            format!("'{path}'"),
            format!("\"{path}\""),
            path.replace(' ', "\\ "),
            format!("file://{} \n", path.replace(' ', "%20")),
        ] {
            assert_eq!(dropped(&form).as_deref(), Some(path), "{form}");
        }
        assert_eq!(mention(path), format!("@\"{path}\" "));
        assert_eq!(mention("shot.png"), "@shot.png ");
        for other in ["", "/etc/passwd", "/gone/shot.png", "shot.png", "a\nb.png"] {
            assert_eq!(dropped(other), None, "{other}");
        }
    }
}
