use std::path::Path;
use std::sync::Arc;

use anyhow::{Context as _, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

/// An image or document attached to a message.
///
/// Images (PNG, JPEG, GIF, WebP) and PDFs are sent to the model as they
/// are. Text files are sent as their text. Anything else a model cannot
/// read, so [`Attachment::from_path`] refuses it up front.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// Such as `image/png` or `application/pdf`.
    pub media_type: String,
    /// The file's bytes, base64-encoded. Shared rather than copied, since
    /// a conversation is handed around whole and a file can be megabytes.
    pub data: Arc<str>,
    /// The file's name, shown to the user and, for documents, the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The data would drown everything else in a log or a failed test.
        write!(f, "Attachment({:?}, {}, {} base64 chars)", self.name, self.media_type, self.data.len())
    }
}

impl Attachment {
    pub fn from_bytes(media_type: impl Into<String>, bytes: &[u8]) -> Self {
        Self { media_type: media_type.into(), data: STANDARD.encode(bytes).into(), name: None }
    }

    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Reads a file, working out its type from its extension, or from its
    /// content when the extension is unknown and the file is text.
    pub fn from_path(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let extension = path.extension().map(|ext| ext.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let media_type = match extension.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "pdf" => "application/pdf",
            _ if std::str::from_utf8(&bytes).is_ok() => "text/plain",
            _ => bail!("{name} is not an image, a PDF or a text file, so a model cannot read it"),
        };
        Ok(Self::from_bytes(media_type, &bytes).named(name))
    }

    /// The file's bytes. Empty if the stored data is not valid base64.
    pub fn bytes(&self) -> Vec<u8> {
        STANDARD.decode(self.data.as_bytes()).unwrap_or_default()
    }

    pub fn is_image(&self) -> bool {
        self.media_type.starts_with("image/")
    }

    /// The file as a `data:` URL.
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.media_type, self.data)
    }

    /// How a file that is not an image or PDF is put in front of a model:
    /// its text, labelled with its name. A file that is not text becomes a
    /// note saying so, which is better than silently dropping it.
    pub(crate) fn as_text_block(&self) -> String {
        let name = self.name.as_deref().unwrap_or("attachment");
        match String::from_utf8(self.bytes()) {
            Ok(text) if self.media_type.starts_with("text/") || self.media_type == "application/json" => {
                format!("<file name=\"{name}\">\n{text}\n</file>")
            }
            _ => format!("[The attached file {name} ({}) is in a format this model cannot read.]", self.media_type),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_typed_by_extension_or_content_and_unreadable_ones_refused() {
        let dir = std::env::temp_dir().join(format!("forge-attachment-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };

        let photo = Attachment::from_path(write("Photo.JPG", &[0xff, 0xd8, 0xff])).unwrap();
        assert_eq!((photo.media_type.as_str(), photo.name.as_deref(), photo.is_image()), ("image/jpeg", Some("Photo.JPG"), true));
        assert_eq!(photo.bytes(), vec![0xff, 0xd8, 0xff]);
        assert_eq!(photo.data_url(), "data:image/jpeg;base64,/9j/");

        let code = Attachment::from_path(write("main.rs", "fn main() {} // caf\u{e9}".as_bytes())).unwrap();
        assert_eq!(code.media_type, "text/plain");
        assert_eq!(code.as_text_block(), "<file name=\"main.rs\">\nfn main() {} // caf\u{e9}\n</file>");

        let binary = Attachment::from_path(write("archive.zip", &[0x50, 0x4b, 0xff, 0xfe]));
        assert!(binary.unwrap_err().to_string().contains("archive.zip is not an image, a PDF or a text file"));
        assert!(Attachment::from_path(dir.join("missing.png")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
