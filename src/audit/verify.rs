//! Inspect the fixed archive layout directly, without extracting any member.
use super::*;
use flate2::bufread::GzDecoder;
use std::io::{BufRead, Read};

struct Hashed<R> {
    inner: R,
    hash: Sha256,
}
impl<R> Hashed<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hash: Sha256::new(),
        }
    }
    fn digest(self) -> String {
        hex::encode(self.hash.finalize())
    }
}
impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(b)?;
        self.hash.update(&b[..n]);
        Ok(n)
    }
}

fn check_member<R: Read>(entry: &tar::Entry<'_, R>, name: &str) -> Result<()> {
    ensure!(
        entry.header().entry_type().is_file()
            && entry.header().mode()? == 0o600
            && entry.path_bytes().as_ref() == name.as_bytes(),
        "unexpected audit archive entry"
    );
    Ok(())
}

fn check_rows<R: BufRead>(mut reader: R, scope: &str, inventory: &mut Inventory) -> Result<usize> {
    let mut count = 0;
    let mut raw = Vec::new();
    loop {
        raw.clear();
        let n = reader
            .by_ref()
            .take(MAX_RECORD_BYTES as u64)
            .read_until(b'\n', &mut raw)?;
        if n == 0 {
            break;
        }
        ensure!(
            raw.last() == Some(&b'\n'),
            "invalid or oversized audit JSON line"
        );
        let record = serde_json::from_slice(&raw).context("invalid audit record JSON")?;
        inventory.observe(&record, scope)?;
        count += 1;
    }
    Ok(count)
}

pub fn verify(
    path: &Path,
    expected_scope: Option<&str>,
    expected_sha256: Option<&str>,
) -> Result<Value> {
    if let Some(scope) = expected_scope {
        check_scope(scope)?;
    }
    if let Some(s) = expected_sha256 {
        ensure!(
            s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid expected SHA-256"
        );
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).context("cannot open audit archive")?;
    ensure!(
        file.metadata()?.is_file(),
        "audit bundle must be a regular file"
    );
    let mut compressed = Hashed::new(file);
    let mut gzip = GzDecoder::new(BufReader::new(&mut compressed));
    let mut archive = tar::Archive::new(&mut gzip);
    let mut entries = archive.entries()?.raw(true);
    let mut first = entries.next().context("audit manifest missing")??;
    check_member(&first, MANIFEST)?;
    ensure!(first.size() <= 65536, "audit manifest exceeds limit");
    let manifest: Manifest =
        serde_json::from_reader(&mut first).context("invalid audit manifest")?;
    drop(first);
    ensure!(
        manifest.format == FORMAT
            && manifest.format_version == VERSION
            && manifest.database_schema > 0
            && manifest.snapshot_at_ms > 0
            && manifest.omission_policy == OMISSIONS
            && manifest.files.len() == DATA_FILES.len() + 1,
        "unsupported audit manifest"
    );
    check_scope(&manifest.scope)?;
    ensure!(
        expected_scope.is_none_or(|s| s == manifest.scope),
        "audit scope does not match"
    );
    let mut inventory = Inventory::default();
    for (member, name) in manifest
        .files
        .iter()
        .zip(DATA_FILES.into_iter().chain([INDEX]))
    {
        ensure!(member.name == name, "invalid audit file list");
        let entry = entries.next().context("missing audit member")??;
        check_member(&entry, name)?;
        ensure!(entry.size() == member.bytes, "audit member size mismatch");
        let mut raw = Hashed::new(entry);
        let count = if name == INDEX {
            io::copy(&mut raw, &mut io::sink())?;
            None
        } else {
            Some(check_rows(
                BufReader::new(&mut raw),
                &manifest.scope,
                &mut inventory,
            )?)
        };
        ensure!(
            member.sha256 == raw.digest(),
            "audit member digest mismatch"
        );
        ensure!(member.records == count, "audit member count mismatch");
    }
    ensure!(entries.next().is_none(), "unexpected extra audit member");
    inventory.check_links()?;
    ensure!(
        inventory.counts == manifest.record_counts,
        "audit record inventory mismatch"
    );

    // The builder writes two zero end blocks. tar consumes the first. Read to
    // the gzip checksum and reject hidden members or an appended gzip stream.
    let mut tail = Vec::new();
    gzip.by_ref().take(1025).read_to_end(&mut tail)?;
    ensure!(
        tail.len() == 512 && tail.iter().all(|v| *v == 0),
        "invalid audit archive terminator"
    );
    ensure!(
        gzip.into_inner().fill_buf()?.is_empty(),
        "trailing audit archive data"
    );
    let sha256 = compressed.digest();
    ensure!(
        expected_sha256.is_none_or(|s| s.eq_ignore_ascii_case(&sha256)),
        "audit archive SHA-256 does not match"
    );
    Ok(
        json!({"verified":true,"format_version":VERSION,"scope":manifest.scope,"records":inventory.ids.len(),
        "record_counts":inventory.counts,"snapshot_at_ms":manifest.snapshot_at_ms,"sha256":sha256}),
    )
}
