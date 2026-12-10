//! File uploads: validation, MIME types, the signed upload and the resulting links.
use crate::client::LinearClient;
use crate::error::Error;
use crate::graphql::operations::upload::{FileUpload, FileUploadVariables, UploadFileHeader};
use crate::hook::Prepared;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
pub const MAX_FILE_SIZE: u64 = 100 * 1024 * 1024;
pub const PUBLIC_SUGGESTION: &str = "Linear only allows public uploads for raster images (png, jpeg, gif, webp, bmp, tiff). Remove --public to upload privately.";
pub fn mime_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "tiff" | "tif" => "image/tiff",
        "pdf" => "application/pdf",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "txt" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "xml" => "text/xml",
        "js" | "mjs" => "text/javascript",
        "ts" | "tsx" => "text/typescript",
        "jsx" => "text/javascript",
        "json" => "application/json",
        "yaml" | "yml" => "text/yaml",
        "toml" => "text/toml",
        "sh" | "bash" => "text/x-shellscript",
        "py" => "text/x-python",
        "rb" => "text/x-ruby",
        "go" => "text/x-go",
        "rs" => "text/x-rust",
        "java" => "text/x-java",
        "c" | "h" => "text/x-c",
        "cpp" | "hpp" => "text/x-c++",
        "zip" => "application/zip",
        "tar" => "application/x-tar",
        "gz" => "application/gzip",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}
pub fn resolve_public(content_type: &str, requested: bool) -> Result<bool, Error> {
    if requested
        && !matches!(
            content_type,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/tiff"
        )
    {
        return Err(
            Error::new(format!("Cannot upload {content_type} to a public URL"))
                .with_hint(PUBLIC_SUGGESTION),
        );
    }
    Ok(requested)
}
pub fn validate_file(path: &Path) -> Result<std::fs::Metadata, Error> {
    let info = std::fs::metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::new(format!("File not found: {}", path.to_string_lossy()))
        } else {
            Error::new(format!("Failed to read file metadata: {}", path.display()))
                .with_source(error)
        }
    })?;
    if !info.is_file() {
        return Err(Error::new(format!("Not a file: {}", path.display()))
            .with_hint("Please provide a path to a valid file"));
    }
    Ok(info)
}
/// Prepares every file, so that one Linear would refuse fails before
/// anything is sent or any hook runs. What is uploaded must still match
/// what is returned here, which the hooks see.
pub fn prepare_all(paths: &[PathBuf], public: bool) -> Result<Vec<(PathBuf, PreparedFile)>, Error> {
    paths
        .iter()
        .map(|path| prepare(path, public).map(|file| (path.clone(), file)))
        .collect()
}
/// A file as its hooks see it, and the SHA-256 of the content they
/// approved, which the bytes uploaded must match. The digest is not part
/// of the hook envelope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedFile {
    pub filename: String,
    pub size: i32,
    pub content_type: &'static str,
    pub public: bool,
    pub sha256: [u8; 32],
}
pub fn prepare(path: &Path, public: bool) -> Result<PreparedFile, Error> {
    let info = validate_file(path)?;
    check_size(info.len())?;
    let content_type = mime_type(path);
    let public = resolve_public(content_type, public)?;
    let filename = path
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or_else(|| Error::new("Upload filename must be valid UTF-8"))?
        .to_owned();
    // The size and digest are those of the content read, even if the file
    // changed since its metadata was.
    let bytes = read(path)?;
    let size = u64::try_from(bytes.len()).expect("a buffer's length fits u64");
    check_size(size)?;
    let size = i32::try_from(size).expect("100MiB fits GraphQL Int");
    Ok(PreparedFile {
        filename,
        size,
        content_type,
        public,
        sha256: digest(&bytes),
    })
}

fn check_size(size: u64) -> Result<(), Error> {
    if size > MAX_FILE_SIZE {
        let hundredths = (u128::from(size) * 100 + 524288) / 1048576;
        let mib = format!("{}.{:02}", hundredths / 100, hundredths % 100);
        return Err(
            Error::new(format!("File too large: {mib}MB exceeds limit of 100MB"))
                .with_hint("Please upload a file smaller than 100MB"),
        );
    }
    Ok(())
}

/// The file's content, read no further than one byte past the limit, so a
/// file that grew since its size was checked is refused without reading
/// all of it.
fn read(path: &Path) -> Result<Vec<u8>, Error> {
    let failed = |error| {
        Error::new(format!("Failed to read upload file: {}", path.display())).with_source(error)
    };
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(failed)?
        .take(MAX_FILE_SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    Ok(bytes)
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The error for a file whose content is no longer what its hooks
/// approved. `earlier` names the files this command already uploaded
/// before it, which nothing links to yet.
pub fn changed(path: &Path, filename: &str, earlier: &[String]) -> Error {
    let mut hint = format!("{filename} was not uploaded");
    match earlier {
        [] => {}
        [one] => hint.push_str(&format!(
            "; {one} was uploaded before it, but nothing links to it"
        )),
        many => hint.push_str(&format!(
            "; {} were uploaded before it, but nothing links to them",
            many.join(", ")
        )),
    }
    hint.push_str(". Run the command again.");
    Error::new(format!("{} changed after its hooks ran", path.display())).with_hint(hint)
}
/// Linear's signed upload headers: an exact repeated key replaces the earlier
/// value, while keys differing only in case are sent as repeated headers.
pub fn signed_headers(
    content_type: &str,
    returned: &[UploadFileHeader],
) -> Result<HeaderMap, Error> {
    let mut entries = vec![("content-type".to_owned(), content_type.to_owned())];
    for header in returned {
        if let Some((_, value)) = entries.iter_mut().find(|(key, _)| key == &header.key) {
            *value = header.value.clone();
        } else {
            entries.push((header.key.clone(), header.value.clone()));
        }
    }
    let mut headers = HeaderMap::new();
    for (key, value) in entries {
        let name = HeaderName::from_bytes(key.as_bytes())
            .map_err(|_| Error::new("Invalid signed upload header name"))?;
        let value = value.trim_matches([' ', '\t', '\r', '\n']);
        let value = HeaderValue::from_str(value)
            .map_err(|_| Error::new("Invalid signed upload header value"))?;
        headers.append(name, value);
    }
    Ok(headers)
}
/// What a `file.upload` of `file` sends: a hook approves these, and the
/// file must still match them when it is sent.
pub fn variables(file: &PreparedFile) -> FileUploadVariables {
    FileUploadVariables {
        content_type: file.content_type.to_owned(),
        filename: file.filename.clone(),
        size: file.size,
        make_public: Some(file.public),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadedFile {
    pub file: PreparedFile,
    pub asset_url: String,
}
/// Uploads `file`, as its hooks approved it in `write`. The bytes sent are
/// read before anything is requested and must hash to the digest the hooks
/// approved; otherwise nothing is sent. `earlier` names the files uploaded
/// before this one, for the error.
pub async fn upload(
    client: &LinearClient,
    path: &Path,
    file: PreparedFile,
    write: Prepared<FileUpload>,
    earlier: &[String],
) -> Result<UploadedFile, Error> {
    assert_eq!(
        write.variables(),
        &variables(&file),
        "the upload sent is the one its hooks approved"
    );
    let bytes = read(path)?;
    if digest(&bytes) != file.sha256 {
        return Err(changed(path, &file.filename, earlier));
    }
    let response: FileUpload = client.mutate(write).await?;
    if !response.file_upload.success {
        return Err(Error::new("Failed to get upload URL from Linear"));
    }
    let target = response
        .file_upload
        .upload_file
        .ok_or_else(|| Error::new("Failed to get upload URL from Linear"))?;
    let headers = signed_headers(file.content_type, &target.headers)?;
    client
        .put_signed(&target.upload_url, headers, bytes)
        .await?;
    Ok(UploadedFile {
        file,
        asset_url: target.asset_url,
    })
}
/// The file as one Markdown link, or an image for an image: its name is
/// escaped and its URL encoded, so neither can add anything to the comment.
pub fn markdown(file: &UploadedFile) -> String {
    format!(
        "{}[{}]({})",
        if file.file.content_type.starts_with("image/") {
            "!"
        } else {
            ""
        },
        link_label(&file.file.filename),
        link_destination(&file.asset_url)
    )
}

/// `text` as the label of a Markdown link: on one line, with every ASCII
/// punctuation character backslash-escaped, so nothing in it is markup or
/// an entity.
fn link_label(text: &str) -> String {
    let mut label = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            label.push(' ');
        } else {
            if c.is_ascii_punctuation() {
                label.push('\\');
            }
            label.push(c);
        }
    }
    label
}

/// `url` as a Markdown link destination: every byte that could end it, start
/// an entity or escape, or is not printable ASCII is percent-encoded.
fn link_destination(url: &str) -> String {
    let mut destination = String::with_capacity(url.len());
    for byte in url.bytes() {
        if byte.is_ascii_graphic() && !b"()<>\\`\"{}|^&".contains(&byte) {
            destination.push(char::from(byte));
        } else {
            destination.push_str(&format!("%{byte:02X}"));
        }
    }
    destination
}
pub fn warning(file: &UploadedFile) -> Option<Vec<u8>> {
    file.file.public.then(|| {
        format!(
            "⚠ Uploaded to a public URL readable by anyone: {}\n",
            file.asset_url
        )
        .into_bytes()
    })
}
pub fn output(file: &UploadedFile) -> Vec<u8> {
    super::outcome::done("Uploaded", "file", &file.file.filename, None).into_bytes()
}
