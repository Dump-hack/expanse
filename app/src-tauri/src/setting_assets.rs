//! Transports the files referenced by settings without accepting a path from a peer.
use crate::settings::{valid_sound_id, validate_css, Backup, Settings, CSS_MAX_BYTES};
use base64::{engine::general_purpose::STANDARD, read::DecoderReader, Engine};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

// Base64 makes each 64 KiB block at most 87,384 ASCII bytes in a JSON frame.
pub const CHUNK_BYTES: usize = 64 * 1024;
// Limits in save_background and add_custom_sound apply to the stored data URL.
pub const IMAGE_MAX_BYTES: usize = 25_000_000;
pub const SOUND_MAX_BYTES: usize = 11_500_000;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "id",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum AssetKey {
    Background,
    Css,
    Sound(String),
}

impl AssetKey {
    pub fn from_settings(settings: &Settings) -> Result<Vec<Self>, String> {
        let mut keys = Vec::new();
        if settings.has_image {
            keys.push(Self::Background);
        }
        if !settings.break_css.is_empty() {
            keys.push(Self::Css);
        }
        let mut sound_ids = HashSet::new();
        for sound in &settings.custom_sounds {
            let key = Self::Sound(sound.id.clone());
            key.validate()?;
            // The default macOS volume is case-insensitive.
            if !sound_ids.insert(sound.id.to_ascii_lowercase()) {
                return Err("Duplicate custom sound ID.".into());
            }
            keys.push(key);
        }
        Ok(keys)
    }

    fn validate(&self) -> Result<(), String> {
        if let Self::Sound(id) = self {
            // These device names remain special with a .txt suffix on Windows.
            let upper = id.to_ascii_uppercase();
            let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || upper
                    .strip_prefix("COM")
                    .or_else(|| upper.strip_prefix("LPT"))
                    .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']));
            if !valid_sound_id(id) || reserved {
                return Err("Invalid custom sound ID.".into());
            }
        }
        Ok(())
    }

    fn max_bytes(&self) -> usize {
        match self {
            Self::Background => IMAGE_MAX_BYTES,
            Self::Css => CSS_MAX_BYTES,
            Self::Sound(_) => SOUND_MAX_BYTES,
        }
    }

    /// Only the application chooses the root. Existing links or special files
    /// must never cause another file's contents to be sent to a peer.
    pub fn path(&self, data_dir: &Path) -> Result<PathBuf, String> {
        self.validate()?;
        check_entry(data_dir, true)?;
        let path = match self {
            Self::Background => data_dir.join("background.txt"),
            Self::Css => data_dir.join("break-theme.css"),
            Self::Sound(id) => {
                let sounds = data_dir.join("sounds");
                check_entry(&sounds, true)?;
                sounds.join(format!("{id}.txt"))
            }
        };
        check_entry(&path, false)?;
        Ok(path)
    }

    fn validate_content(&self, content: &[u8]) -> Result<(), String> {
        self.validate()?;
        if content.is_empty() || content.len() > self.max_bytes() {
            return Err("Setting asset exceeds the size limit or is empty.".into());
        }
        let text = std::str::from_utf8(content).map_err(|_| "Setting asset must be UTF-8.")?;
        if *self == Self::Css {
            validate_css(text)?;
            return Ok(());
        }
        let (header, payload) = text.split_once(',').ok_or("Invalid media data URL.")?;
        let (media_header, base64) = match header.strip_suffix(";base64") {
            Some(mime) => (mime, true),
            None => (header, false),
        };
        let mut fields = media_header.split(';');
        let media_type = fields.next().unwrap_or_default();
        let token = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".+_-".contains(&c))
        };
        let subtype = match self {
            Self::Background => media_type.strip_prefix("data:image/"),
            Self::Sound(_) => media_type
                .strip_prefix("data:audio/")
                .or_else(|| media_type.strip_prefix("data:video/")),
            Self::Css => unreachable!(),
        }
        .ok_or("Wrong media type for setting asset.")?;
        if !token(subtype)
            || !fields.all(|p| {
                p.eq_ignore_ascii_case("utf8")
                    || p.split_once('=').is_some_and(|(k, v)| token(k) && token(v))
            })
            || payload.is_empty()
        {
            return Err("Invalid media data URL.".into());
        }
        if base64 {
            // Stream through the decoder to check alphabet, complete groups and
            // padding without allocating a second copy of a large image.
            io::copy(
                &mut DecoderReader::new(payload.as_bytes(), &STANDARD),
                &mut io::sink(),
            )
            .map_err(|_| "Invalid media base64 payload.")?;
        } else {
            // Backups can contain percent-encoded data URLs. Backgrounds also
            // reach CSS url(...), so literal quotes, parentheses and whitespace
            // are not safe here; those characters must be percent-encoded.
            let mut bytes = payload.bytes();
            while let Some(c) = bytes.next() {
                if c == b'%' {
                    if !(bytes.next().is_some_and(|v| v.is_ascii_hexdigit())
                        && bytes.next().is_some_and(|v| v.is_ascii_hexdigit()))
                    {
                        return Err("Malformed percent-encoded media payload.".into());
                    }
                } else if !(c.is_ascii_alphanumeric() || b"-._~:/?@!$&*+,;=".contains(&c)) {
                    return Err("Unsafe character in media data URL.".into());
                }
            }
        }
        Ok(())
    }
}

fn check_entry(path: &Path, directory: bool) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) if (directory && m.is_dir()) || (!directory && m.is_file()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
        Ok(_) => Err("Refusing a symlink or special file in setting asset storage.".into()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetRef {
    pub key: AssetKey,
    pub sha256: String,
    pub bytes: usize,
}

fn sha256(content: &[u8]) -> String {
    digest(&SHA256, content)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl AssetRef {
    pub fn from_content(key: AssetKey, content: &[u8]) -> Result<Self, String> {
        key.validate_content(content)?;
        Ok(Self {
            key,
            sha256: sha256(content),
            bytes: content.len(),
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        self.key.validate()?;
        if self.bytes == 0 || self.bytes > self.key.max_bytes() {
            return Err("Invalid setting asset size.".into());
        }
        if self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err("Invalid setting asset SHA-256.".into());
        }
        Ok(())
    }

    /// A group-scoped immutable cache can use this directory with the same
    /// path and I/O routines as the active settings directory.
    pub fn cache_dir(&self, group_asset_root: &Path) -> Result<PathBuf, String> {
        self.validate()?;
        check_entry(group_asset_root, true)?;
        let dir = group_asset_root.join(&self.sha256);
        check_entry(&dir, true)?;
        Ok(dir)
    }

    pub fn chunk_count(&self) -> usize {
        self.bytes.div_ceil(CHUNK_BYTES)
    }

    fn chunk_range(&self, index: usize) -> Result<std::ops::Range<usize>, String> {
        self.validate()?;
        if index >= self.chunk_count() {
            return Err("Invalid setting asset chunk index.".into());
        }
        let start = index * CHUNK_BYTES;
        Ok(start..self.bytes.min(start + CHUNK_BYTES))
    }

    #[cfg(test)]
    pub fn chunk(&self, content: &[u8], index: usize) -> Result<WireChunk, String> {
        let range = self.chunk_range(index)?;
        if content.len() != self.bytes {
            return Err("Setting asset size changed.".into());
        }
        Ok(WireChunk {
            asset: self.clone(),
            index,
            data: STANDARD.encode(&content[range]),
        })
    }

    /// Serve from an already-verified immutable cache. The receiver still
    /// verifies the complete digest before publishing the file.
    pub fn read_chunk(&self, data_dir: &Path, index: usize) -> Result<WireChunk, String> {
        let range = self.chunk_range(index)?;
        let mut file = File::open(self.key.path(data_dir)?).map_err(|e| e.to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() != self.bytes as u64 {
            return Err("Setting asset size changed.".into());
        }
        file.seek(SeekFrom::Start(range.start as u64))
            .map_err(|e| e.to_string())?;
        let mut data = vec![0; range.len()];
        file.read_exact(&mut data).map_err(|e| e.to_string())?;
        Ok(WireChunk {
            asset: self.clone(),
            index,
            data: STANDARD.encode(data),
        })
    }

    pub fn matches_file(&self, data_dir: &Path) -> Result<bool, String> {
        self.validate()?;
        let path = self.key.path(data_dir)?;
        match fs::metadata(&path) {
            Ok(m) if m.len() == self.bytes as u64 => (),
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.to_string()),
        }
        let data = read_bounded(&path, self.bytes)?;
        if sha256(&data) != self.sha256 {
            return Ok(false);
        }
        self.key.validate_content(&data)?;
        Ok(true)
    }

    pub fn write_content(&self, data_dir: &Path, content: &[u8]) -> Result<(), String> {
        self.validate()?;
        if content.len() != self.bytes || sha256(content) != self.sha256 {
            return Err(
                "Setting asset content does not match the advertised SHA-256 or size.".into(),
            );
        }
        self.key.validate_content(content)?;
        let path = self.key.path(data_dir)?;
        let parent = path.parent().ok_or("Setting asset directory is missing.")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let temporary = parent.join(format!(".setting-{}.tmp", Uuid::new_v4()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary).map_err(|e| e.to_string())?;
        let result = (|| {
            file.write_all(content)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(|e| e.to_string())
    }
}

fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > max as u64 {
        return Err("Setting asset exceeds the size limit.".into());
    }
    let mut data = Vec::with_capacity(len as usize);
    file.take(max as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > max {
        return Err("Setting asset grew beyond the size limit.".into());
    }
    Ok(data)
}

pub fn read_asset(data_dir: &Path, key: &AssetKey) -> Result<(AssetRef, Vec<u8>), String> {
    let data = read_bounded(&key.path(data_dir)?, key.max_bytes())?;
    Ok((AssetRef::from_content(key.clone(), &data)?, data))
}

/// Installs the backup's attachments and commits the settings as one operation.
/// Keep originals on the same volume until the settings commit succeeds.
pub fn restore_backup_assets(
    data_dir: &Path,
    backup: &Backup,
    save: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    AssetKey::from_settings(&backup.settings)?;
    check_entry(data_dir, true)?;
    fs::create_dir_all(data_dir).map_err(|error| error.to_string())?;
    let work = tempfile::Builder::new()
        .prefix(".restore-settings-")
        .tempdir_in(data_dir)
        .map_err(|error| error.to_string())?;
    let mut incoming = Vec::new();
    let mut stage = |key: AssetKey, text: &str| -> Result<(), String> {
        let destination = key.path(data_dir)?;
        let temporary = key.path(work.path())?;
        let asset = AssetRef::from_content(key, text.as_bytes())?;
        asset.write_content(work.path(), text.as_bytes())?;
        incoming.push((temporary, destination));
        Ok(())
    };
    if let Some(background) = &backup.background {
        stage(AssetKey::Background, background)?;
    }
    if let Some(css) = &backup.css {
        stage(AssetKey::Css, css)?;
    }
    for sound in &backup.sounds {
        stage(AssetKey::Sound(sound.id.clone()), &sound.data_url)?;
    }

    let mut existing = Vec::new();
    for key in [AssetKey::Background, AssetKey::Css] {
        let path = key.path(data_dir)?;
        if path.is_file() {
            existing.push(path);
        }
    }
    let sound_dir = data_dir.join("sounds");
    check_entry(&sound_dir, true)?;
    if sound_dir.is_dir() {
        for entry in fs::read_dir(&sound_dir).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            if entry.path().extension().is_some_and(|ext| ext == "txt")
                && entry.file_type().map_err(|error| error.to_string())?.is_file()
            {
                existing.push(entry.path());
            }
        }
    }
    if !backup.sounds.is_empty() {
        fs::create_dir_all(&sound_dir).map_err(|error| error.to_string())?;
    }

    let mut originals = Vec::new();
    let mut installed = Vec::new();
    let result = (|| {
        for path in existing {
            let relative = path.strip_prefix(data_dir).map_err(|error| error.to_string())?;
            let original = work.path().join("originals").join(relative);
            fs::create_dir_all(original.parent().ok_or("Missing attachment backup directory.")?)
                .map_err(|error| error.to_string())?;
            fs::rename(&path, &original).map_err(|error| error.to_string())?;
            originals.push((original, path));
        }
        for (staged, destination) in incoming {
            fs::rename(staged, &destination).map_err(|error| error.to_string())?;
            installed.push(destination);
        }
        save()
    })();
    if let Err(error) = result {
        let mut rollback_failed = false;
        for path in installed.into_iter().rev() {
            rollback_failed |= fs::remove_file(path).is_err();
        }
        for (original, destination) in originals.into_iter().rev() {
            rollback_failed |= fs::rename(original, destination).is_err();
        }
        if rollback_failed {
            let recovery = work.keep();
            return Err(format!(
                "{error}. Some original attachments could not be restored. Recovery folder: {}",
                recovery.display()
            ));
        }
        return Err(error);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireChunk {
    pub asset: AssetRef,
    pub index: usize,
    pub data: String,
}

/// Allocate slots only after checking limits; a partial transfer cannot modify
/// an active file. The caller scopes each assembly to a peer and group revision.
pub struct Assembly {
    asset: AssetRef,
    chunks: Vec<Option<Vec<u8>>>,
    remaining: usize,
}

impl Assembly {
    pub fn new(asset: &AssetRef) -> Result<Self, String> {
        asset.validate()?;
        let remaining = asset.chunk_count();
        Ok(Self {
            asset: asset.clone(),
            chunks: vec![None; remaining],
            remaining,
        })
    }

    pub fn push(&mut self, chunk: WireChunk) -> Result<bool, String> {
        if chunk.asset != self.asset {
            return Err("Chunk belongs to a different setting asset.".into());
        }
        let length = self.asset.chunk_range(chunk.index)?.len();
        if chunk.data.len() != length.div_ceil(3) * 4 {
            return Err("Invalid setting asset chunk length.".into());
        }
        let data = STANDARD
            .decode(chunk.data)
            .map_err(|_| "Invalid setting asset chunk encoding.")?;
        if data.len() != length {
            return Err("Incorrect decoded setting asset chunk length.".into());
        }
        match &self.chunks[chunk.index] {
            Some(previous) if *previous != data => {
                return Err("Conflicting duplicate setting asset chunk.".into())
            }
            Some(_) => (),
            None => {
                self.chunks[chunk.index] = Some(data);
                self.remaining -= 1;
            }
        }
        Ok(self.remaining == 0)
    }

    pub fn install(self, data_dir: &Path) -> Result<(), String> {
        if self.remaining != 0 {
            return Err("Setting asset transfer is incomplete.".into());
        }
        let mut content = Vec::with_capacity(self.asset.bytes);
        for part in self.chunks.into_iter().flatten() {
            content.extend_from_slice(&part);
        }
        self.asset.write_content(data_dir, &content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::CustomSound;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("expanse-setting-assets-{}", Uuid::new_v4()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn settings_restore_keeps_original_attachments_if_the_settings_write_fails() {
        let dir = TestDir::new();
        let background = dir.0.join("background.txt");
        let css = dir.0.join("break-theme.css");
        let sounds = dir.0.join("sounds");
        fs::create_dir(&sounds).unwrap();
        fs::write(&background, "old background").unwrap();
        fs::write(&css, "old theme").unwrap();
        fs::write(sounds.join("old.txt"), "old sound").unwrap();
        fs::write(sounds.join("notes.md"), "unrelated").unwrap();
        let backup = crate::settings::parse_backup(
            r#"{"expanse_backup":1,"settings":{"work_mins":45},"background":"data:image/png;base64,AQIDBA==","css":".title {color:red}","sounds":[{"id":"new","name":"New sound","data_url":"data:audio/wav;base64,AQIDBA=="}]}"#,
        )
        .unwrap();

        let result = restore_backup_assets(&dir.0, &backup, || {
            assert_eq!(fs::read_to_string(&background).unwrap(), "data:image/png;base64,AQIDBA==");
            assert!(sounds.join("new.txt").is_file());
            Err("settings write failed".into())
        });
        assert_eq!(result.unwrap_err(), "settings write failed");
        assert_eq!(fs::read_to_string(&background).unwrap(), "old background");
        assert_eq!(fs::read_to_string(&css).unwrap(), "old theme");
        assert_eq!(fs::read_to_string(sounds.join("old.txt")).unwrap(), "old sound");
        assert!(!sounds.join("new.txt").exists());
        assert_eq!(fs::read_to_string(sounds.join("notes.md")).unwrap(), "unrelated");

        restore_backup_assets(&dir.0, &backup, || Ok(())).unwrap();
        assert!(!sounds.join("old.txt").exists());
        assert_eq!(fs::read_to_string(sounds.join("new.txt")).unwrap(), "data:audio/wav;base64,AQIDBA==");
        assert_eq!(fs::read_to_string(sounds.join("notes.md")).unwrap(), "unrelated");
    }

    #[test]
    fn keys_follow_settings_and_never_use_display_names_as_paths() {
        let mut settings = Settings::default();
        assert!(AssetKey::from_settings(&settings).unwrap().is_empty());
        settings.has_image = true;
        settings.break_css = "../../my-theme.css".into();
        settings.custom_sounds.push(CustomSound {
            id: "s_1".into(),
            name: "../ring".into(),
        });
        assert_eq!(
            AssetKey::from_settings(&settings).unwrap(),
            vec![
                AssetKey::Background,
                AssetKey::Css,
                AssetKey::Sound("s_1".into())
            ]
        );
        let dir = TestDir::new();
        assert_eq!(
            AssetKey::Css.path(&dir.0).unwrap(),
            dir.0.join("break-theme.css")
        );
        assert_eq!(
            AssetKey::Sound("s_1".into()).path(&dir.0).unwrap(),
            dir.0.join("sounds/s_1.txt")
        );
        settings.custom_sounds.push(CustomSound {
            id: "S_1".into(),
            name: "Another ring".into(),
        });
        assert!(AssetKey::from_settings(&settings).is_err());
        for id in ["", ".", "../name", "/tmp/name", "x\\y", "CON", "lPt1"] {
            assert!(AssetKey::Sound(id.into()).path(&dir.0).is_err(), "{id}");
        }
    }

    #[test]
    fn media_and_css_are_checked_after_transport_decoding() {
        for data in [
            "data:image/png;base64,AQIDBA==",
            "data:image/svg+xml,%3Csvg%20%2F%3E",
            "data:image/svg+xml;charset=utf-8,%3Csvg%20%2F%3E",
        ] {
            assert!(AssetRef::from_content(AssetKey::Background, data.as_bytes()).is_ok());
        }
        for data in [
            "data:text/html;base64,AAAA",
            "data:image/png;base64,",
            "data:image/png;base64,AQ==BAD",
            "data:image/png;base64,<",
            "data:image/svg+xml,%3",
            "data:image/png,')",
            "https://example.invalid/image",
        ] {
            assert!(
                AssetRef::from_content(AssetKey::Background, data.as_bytes()).is_err(),
                "{data}"
            );
        }
        let sound = AssetKey::Sound("test".into());
        for data in ["data:audio/mpeg;base64,AAAA", "data:video/mp4;base64,AAAA"] {
            assert!(AssetRef::from_content(sound.clone(), data.as_bytes()).is_ok());
        }
        assert!(AssetRef::from_content(sound, b"data:image/png;base64,AAAA").is_err());
        assert!(AssetRef::from_content(
            AssetKey::Css,
            b"@import 'https://example.invalid/theme.css';"
        )
        .is_err());
        assert!(AssetRef::from_content(AssetKey::Css, &[255]).is_err());
        assert!(AssetRef::from_content(AssetKey::Css, &vec![b'x'; CSS_MAX_BYTES + 1]).is_err());
    }

    #[test]
    fn multi_chunk_round_trip_is_retryable_atomic_and_content_addressed() {
        let dir = TestDir::new();
        let mut data = format!(
            "/*{}*/ .time {{ color: gold }}",
            "x".repeat(CHUNK_BYTES * 2)
        )
        .into_bytes();
        // Split inside a multi-byte UTF-8 character.
        data.splice(CHUNK_BYTES - 1..CHUNK_BYTES + 1, "é".bytes());
        let asset = AssetRef::from_content(AssetKey::Css, &data).unwrap();
        assert_eq!(asset.chunk_count(), 3);
        let cache = asset.cache_dir(&dir.0.join("group-cache")).unwrap();
        asset.write_content(&cache, &data).unwrap();
        assert_eq!(
            read_asset(&cache, &AssetKey::Css).unwrap(),
            (asset.clone(), data.clone())
        );
        let mut receiver = Assembly::new(&asset).unwrap();
        for (i, complete) in [(2, false), (2, false), (0, false), (1, true)] {
            let chunk = asset.read_chunk(&cache, i).unwrap();
            assert_eq!(chunk, asset.chunk(&data, i).unwrap());
            let json = serde_json::to_vec(&chunk).unwrap();
            assert!(json.len() < 96 * 1024);
            assert_eq!(
                receiver
                    .push(serde_json::from_slice(&json).unwrap())
                    .unwrap(),
                complete
            );
        }
        assert!(!asset.matches_file(&dir.0).unwrap());
        receiver.install(&dir.0).unwrap();
        assert!(asset.matches_file(&dir.0).unwrap());
        fs::remove_file(AssetKey::Css.path(&dir.0).unwrap()).unwrap();
        assert!(!asset.matches_file(&dir.0).unwrap());
        assert!(asset.matches_file(&cache).unwrap());
    }

    #[test]
    fn incomplete_corrupt_or_invalid_content_preserves_previous_settings_asset() {
        let dir = TestDir::new();
        let old = b".old{}";
        AssetRef::from_content(AssetKey::Css, old)
            .unwrap()
            .write_content(&dir.0, old)
            .unwrap();
        let data = format!("/*{}*/.new{{}}", "a".repeat(CHUNK_BYTES)).into_bytes();
        let asset = AssetRef::from_content(AssetKey::Css, &data).unwrap();
        let mut incomplete = Assembly::new(&asset).unwrap();
        incomplete.push(asset.chunk(&data, 0).unwrap()).unwrap();
        assert!(incomplete.install(&dir.0).is_err());
        let mut broken = data.clone();
        broken[10] = b'b';
        let mut receiver = Assembly::new(&asset).unwrap();
        assert!(!receiver.push(asset.chunk(&broken, 0).unwrap()).unwrap());
        assert!(receiver.push(asset.chunk(&data, 0).unwrap()).is_err());
        assert!(receiver.push(asset.chunk(&data, 1).unwrap()).unwrap());
        assert!(receiver.install(&dir.0).is_err());
        // A peer can advertise the correct digest of an invalid stylesheet.
        let invalid = b"@import 'remote.css';";
        let fake = AssetRef {
            key: AssetKey::Css,
            sha256: sha256(invalid),
            bytes: invalid.len(),
        };
        let mut receiver = Assembly::new(&fake).unwrap();
        assert!(receiver.push(fake.chunk(invalid, 0).unwrap()).unwrap());
        assert!(receiver.install(&dir.0).is_err());
        assert_eq!(read_asset(&dir.0, &AssetKey::Css).unwrap().1, old);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn malformed_references_and_chunk_boundaries_are_rejected_before_allocation() {
        let dir = TestDir::new();
        let asset = AssetRef::from_content(AssetKey::Css, b".t{}").unwrap();
        for len in [0, CSS_MAX_BYTES + 1, usize::MAX] {
            let invalid = AssetRef {
                bytes: len,
                ..asset.clone()
            };
            assert!(Assembly::new(&invalid).is_err());
        }
        let invalid = AssetRef {
            sha256: "../elsewhere".into(),
            ..asset.clone()
        };
        assert!(invalid.cache_dir(&dir.0).is_err());
        assert!(asset.chunk(b".t{}", usize::MAX).is_err());
        let mut receiver = Assembly::new(&asset).unwrap();
        let chunk = asset.chunk(b".t{}", 0).unwrap();
        assert!(receiver
            .push(WireChunk {
                index: 1,
                ..chunk.clone()
            })
            .is_err());
        assert!(receiver
            .push(WireChunk {
                data: "AAAAAAAA".into(),
                ..chunk.clone()
            })
            .is_err());
        assert!(receiver
            .push(WireChunk {
                data: "/////////".into(),
                ..chunk.clone()
            })
            .is_err());
        let wrong = AssetRef {
            key: AssetKey::Background,
            ..asset
        };
        assert!(receiver
            .push(WireChunk {
                asset: wrong,
                ..chunk
            })
            .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_escape_the_cache_or_settings_directory() {
        use std::os::unix::fs::symlink;
        let dir = TestDir::new();
        let outside = TestDir::new();
        let data = b"data:audio/mp4;base64,AQID";
        let key = AssetKey::Sound("s1".into());
        let asset = AssetRef::from_content(key.clone(), data).unwrap();
        fs::write(outside.0.join("s1.txt"), data).unwrap();
        symlink(&outside.0, dir.0.join("sounds")).unwrap();
        assert!(read_asset(&dir.0, &key).is_err());
        assert!(asset.write_content(&dir.0, data).is_err());
        assert!(key.path(&dir.0).is_err());
        symlink(&outside.0, dir.0.join(&asset.sha256)).unwrap();
        assert!(asset.cache_dir(&dir.0).is_err());
        symlink(outside.0.join("s1.txt"), dir.0.join("background.txt")).unwrap();
        assert!(read_asset(&dir.0, &AssetKey::Background).is_err());
        assert_eq!(fs::read(outside.0.join("s1.txt")).unwrap(), data);
    }
}
