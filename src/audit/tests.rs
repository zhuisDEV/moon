use super::*;
use flate2::read::GzDecoder;
use serde_json::Value;
use std::io::Read;
use tempfile::tempdir;

const ACTOR: &str = "discord:10000000000000001";

fn entries(path: &Path) -> BTreeMap<String, Vec<u8>> {
    tar::Archive::new(GzDecoder::new(File::open(path).unwrap()))
        .entries()
        .unwrap()
        .map(|e| {
            let mut e = e.unwrap();
            let name = e.path().unwrap().to_str().unwrap().to_string();
            let mut data = vec![];
            e.read_to_end(&mut data).unwrap();
            (name, data)
        })
        .collect()
}

fn pack(path: &Path, data: &BTreeMap<String, Vec<u8>>) {
    let gzip = GzEncoder::new(File::create(path).unwrap(), Compression::fast());
    let mut tar = Builder::new(gzip);
    for name in [MANIFEST].into_iter().chain(DATA_FILES).chain([INDEX]) {
        let mut h = Header::new_ustar();
        h.set_mode(0o600);
        h.set_size(data[name].len() as u64);
        tar.append_data(&mut h, name, data[name].as_slice())
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
}

#[test]
fn portable_bundle_is_private_linked_scoped_and_verifiable_without_database() {
    let tmp = tempdir().unwrap();
    let db = tmp.path().join("db");
    let output = tmp.path().join("audit.tar.gz");
    let mut store = Store::open(&db, 8).unwrap();
    let wording = "Use the violet filter <script>window.test=1</script>.";
    store.publish_memory(ACTOR, "fact", wording, None).unwrap();
    let scope = store.public_memory_scope().unwrap();
    let receipt = export(&store, &scope, &output).unwrap();
    assert!(export(&store, &scope, &output).is_err());
    let other = tmp.path().join("empty.tar.gz");
    export(&store, "unrelated-scope", &other).unwrap();
    drop(store);
    fs::remove_file(db).unwrap();
    assert_eq!(
        verify(&other, Some("unrelated-scope"), None).unwrap()["records"],
        0
    );
    assert_eq!(
        verify(&output, Some(&scope), receipt["sha256"].as_str()).unwrap()["verified"],
        true
    );
    assert!(verify(&output, Some("other"), None).is_err());
    assert!(verify(&output, None, Some(&"a".repeat(64))).is_err());
    let members = entries(&output);
    let rows = String::from_utf8(members[DATA_FILES[0]].clone()).unwrap();
    assert!(rows.contains(wording));
    let manifest: Value = serde_json::from_slice(&members[MANIFEST]).unwrap();
    assert_eq!(manifest["scope"], scope);
    let html = std::str::from_utf8(&members[INDEX]).unwrap();
    assert!(html.contains("&lt;script&gt;") && !html.contains("<script>"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&output).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // Tampering with payload and recompressing must fail even without a pinned outer digest.
    let mut data = members;
    data.get_mut(INDEX).unwrap()[0] = b'!';
    let modified = tmp.path().join("tampered");
    pack(&modified, &data);
    assert!(verify(&modified, None, None).is_err());
    fs::OpenOptions::new()
        .append(true)
        .open(&output)
        .unwrap()
        .write_all(b"unexpected")
        .unwrap();
    assert!(verify(&output, None, None).is_err());
}

#[test]
fn projections_share_the_read_snapshot_while_another_writer_commits() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("db");
    let mut writer = Store::open(&path, 8).unwrap();
    writer
        .publish_memory(ACTOR, "fact", "First published original.", None)
        .unwrap();
    let scope = writer.public_memory_scope().unwrap();
    let reader = Store::open_existing(&path, 8).unwrap();
    let tx = reader.connection.unchecked_transaction().unwrap();
    let pinned: i64 = tx
        .query_row("SELECT count(*) FROM memory_publications", [], |r| r.get(0))
        .unwrap();
    assert_eq!(pinned, 1);
    writer
        .publish_memory(ACTOR, "fact", "Later published original.", None)
        .unwrap();
    let staging = tempdir().unwrap();
    projections(&tx, &scope, staging.path()).unwrap();
    let rows = fs::read_to_string(staging.path().join(DATA_FILES[0])).unwrap();
    assert!(
        rows.contains("First published original.") && !rows.contains("Later published original.")
    );
    tx.commit().unwrap();
    let path = tmp.path().join("later.tar.gz");
    export(&reader, &scope, &path).unwrap();
    assert!(
        std::str::from_utf8(&entries(&path)[DATA_FILES[0]])
            .unwrap()
            .contains("Later published original.")
    );
}

#[test]
fn offline_verifier_rejects_mixed_scopes_and_dangling_links_even_with_matching_digests() {
    let tmp = tempdir().unwrap();
    let mut store = Store::open(tmp.path().join("db"), 8).unwrap();
    store
        .publish_memory(ACTOR, "fact", "The calibration original.", None)
        .unwrap();
    let scope = store.public_memory_scope().unwrap();
    let path = tmp.path().join("original.tar.gz");
    export(&store, &scope, &path).unwrap();
    for (field, value, message) in [
        ("scope", json!("other-owner"), "scope mismatch"),
        (
            "references",
            json!(["withheld-target"]),
            "no authorised record",
        ),
    ] {
        let mut data = entries(&path);
        let name = DATA_FILES[0];
        let mut record: Value = serde_json::from_slice(&data[name]).unwrap();
        record[field] = value;
        let mut bytes = serde_json::to_vec(&record).unwrap();
        bytes.push(b'\n');
        let mut manifest: Manifest = serde_json::from_slice(&data[MANIFEST]).unwrap();
        manifest.files[0].bytes = bytes.len() as u64;
        manifest.files[0].sha256 = hex::encode(Sha256::digest(&bytes));
        data.insert(name.into(), bytes);
        data.insert(MANIFEST.into(), serde_json::to_vec(&manifest).unwrap());
        let altered = tmp.path().join(field);
        pack(&altered, &data);
        assert!(
            verify(&altered, Some(&scope), None)
                .unwrap_err()
                .to_string()
                .contains(message)
        );
    }
}
