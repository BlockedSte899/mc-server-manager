use super::*;
#[test]
fn confined_paths_and_nonexistent_ancestors() {
    let root = tempfile::tempdir().unwrap();
    for bad in [
        "/etc/passwd",
        "../escape",
        "a/../b",
        "C:/evil",
        "a\\b",
        "a\0b",
        "a//b",
        ".",
    ] {
        assert!(resolve(root.path(), bad).is_err(), "{bad}");
    }
    assert_eq!(
        resolve(root.path(), "a/new").unwrap(),
        root.path().join("a/new")
    );
    assert!(delete_many(root.path(), &["".into()]).is_err());
    assert!(rename(root.path(), "", "x").is_err());
    #[cfg(unix)]
    {
        let out = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(out.path(), root.path().join("link")).unwrap();
        assert!(resolve(root.path(), "link/new/file").is_err());
        assert!(create_entry(root.path(), "link/new", false).is_err());
    }
}
#[test]
fn create_rename_copy_move_normalize_and_collisions() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    create_entry(r, "nest", true).unwrap();
    create_entry(r, "nest/empty", true).unwrap();
    fs::write(r.join("nest/a.txt"), "hello").unwrap();
    assert!(create_entry(r, "nest/a.txt", false).is_err());
    assert!(rename(r, "nest/a.txt", "..").is_err());
    assert!(copy_move(r, &["nest".into()], "nest/empty", false).is_err());
    copy_move(r, &["nest".into(), "nest/a.txt".into()], "", false).unwrap();
    assert_eq!(fs::read(r.join("nest (1)/a.txt")).unwrap(), b"hello");
    copy_move(r, &["nest/a.txt".into()], "nest", true).unwrap();
    assert!(!r.join("nest/a (1).txt").exists());
    copy_move(r, &["nest/a.txt".into()], "nest", false).unwrap();
    assert!(r.join("nest/a (1).txt").exists());
    assert!(rename(r, "nest/a.txt", "a (1).txt").is_err());
    assert_eq!(
        delete_many(r, &["nest (1)".into(), "nest (1)/a.txt".into()]).unwrap(),
        1
    );
    assert!(!r.join("nest (1)").exists());
}
#[test]
fn list_sort_u64_and_upload() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    create_entry(r, "dir", true).unwrap();
    fs::write(r.join("z"), "zzzz").unwrap();
    fs::write(r.join("a"), "a").unwrap();
    let mut list = list(r, "").unwrap();
    assert_eq!(list.len(), 3);
    assert!(list[0].is_dir);
    sort_entries(&mut list, "size", true);
    assert_eq!(list[1].name, "z");
    sort_entries(&mut list, "name", false);
    assert_eq!(list[1].name, "a");
    assert!(size_text(u64::MAX).ends_with("GiB"));
    assert!(self::list(r, "missing").is_err());
    upload_many(r, "", &[r.join("a").to_string_lossy().into_owned()]).unwrap();
    assert_eq!(fs::read(r.join("a (1)")).unwrap(), b"a");
}
#[test]
fn editor_limits_binary_atomic_conflict() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::write(r.join("text"), "old\n").unwrap();
    save_document(r, "text", "old\n", "new").unwrap();
    assert_eq!(read_text(r, "text").unwrap(), "new");
    assert!(save_document(r, "text", "old\n", "bad").is_err());
    assert_eq!(read_text(r, "text").unwrap(), "new");
    for bytes in [vec![0], vec![255], vec![b'x'; MAX_READ_BYTES as usize + 1]] {
        fs::write(r.join("binary"), bytes).unwrap();
        assert!(read_text(r, "binary").is_err());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(r.join("text"), fs::Permissions::from_mode(0o640)).unwrap();
        save_document(r, "text", "new", "newer").unwrap();
        assert_eq!(
            fs::metadata(r.join("text")).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
fn zip(r: &Path, name: &str, entries: &[(&str, &[u8])]) {
    let mut z = zip::ZipWriter::new(File::create(r.join(name)).unwrap());
    for (path, data) in entries {
        z.start_file(*path, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
}
#[test]
fn archive_roundtrip_empty_dirs_self_exclusion() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::create_dir_all(r.join("nest/empty/deep")).unwrap();
    fs::write(r.join("nest/file"), "payload").unwrap();
    make_archive(
        r,
        &["nest".into(), "nest/file".into()],
        "nest",
        "copy".into(),
    )
    .unwrap();
    let z = zip::ZipArchive::new(File::open(r.join("nest/copy.zip")).unwrap()).unwrap();
    assert_eq!(z.len(), 4);
    drop(z);
    fs::create_dir(r.join("out")).unwrap();
    extract_archive(r, "nest/copy.zip", "out").unwrap();
    assert!(r.join("out/nest/empty/deep").is_dir());
    assert_eq!(fs::read(r.join("out/nest/file")).unwrap(), b"payload");
    assert!(make_archive(r, &["nest".into()], "", "../evil".into()).is_err());
}
#[test]
fn archive_rejects_paths_limits_conflicts_before_writes() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::create_dir(r.join("out")).unwrap();
    fs::write(r.join("out/keep"), "original").unwrap();
    for bad in [
        "../evil",
        "/absolute",
        "C:/evil",
        "a\\..\\evil",
        "a/../evil",
    ] {
        zip(r, "bad.zip", &[("first", b"new"), (bad, b"bad")]);
        assert!(extract_archive(r, "bad.zip", "out").is_err());
        assert!(!r.join("out/first").exists());
    }
    zip(r, "bad.zip", &[("first", b"new"), ("keep", b"bad")]);
    assert!(extract_archive(r, "bad.zip", "out").is_err());
    assert_eq!(fs::read(r.join("out/keep")).unwrap(), b"original");
    assert!(!r.join("out/first").exists());
    zip(r, "bad.zip", &[("big", &[b'x'; 1024])]);
    assert!(extract_with_limits(r, "bad.zip", "out", 10, 100).is_err());
    assert!(!r.join("out/big").exists());
    assert!(extract_with_limits(r, "bad.zip", "out", 0, 10000).is_err());
    // A lying uncompressed size cannot evade the observed-read budget. Payload
    // is stored so this exercises streaming bytes rather than a huge allocation.
    {
        let mut z = zip::ZipWriter::new(File::create(r.join("observed.zip")).unwrap());
        z.start_file(
            "observed",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        z.write_all(&[b'x'; 1024]).unwrap();
        z.finish().unwrap();
    }
    let mut bytes = fs::read(r.join("observed.zip")).unwrap();
    let central = bytes.windows(4).position(|b| b == b"PK\x01\x02").unwrap();
    bytes[central + 24..central + 28].copy_from_slice(&1u32.to_le_bytes());
    fs::write(r.join("observed.zip"), bytes).unwrap();
    assert!(extract_with_limits(r, "observed.zip", "out", 10, 100).is_err());
    assert!(!r.join("out/observed").exists());
    zip(r, "metadata.zip", &[("file", b"x")]);
    let mut bytes = fs::read(r.join("metadata.zip")).unwrap();
    let end = bytes.windows(4).rposition(|b| b == b"PK\x05\x06").unwrap();
    bytes[end + 8..end + 10].copy_from_slice(&10001u16.to_le_bytes());
    bytes[end + 10..end + 12].copy_from_slice(&10001u16.to_le_bytes());
    fs::write(r.join("metadata.zip"), bytes).unwrap();
    assert!(extract_archive(r, "metadata.zip", "out")
        .unwrap_err()
        .contains("central directory"));
}
#[test]
fn recursive_symlinks_rejected() {
    #[cfg(unix)]
    {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        fs::create_dir(r.join("nest")).unwrap();
        std::os::unix::fs::symlink(r.join("nest"), r.join("nest/cycle")).unwrap();
        assert!(copy_move(r, &["nest".into()], "", false).is_err());
        assert!(make_archive(r, &["nest".into()], "", "bad".into()).is_err());
        assert!(!r.join("bad.zip").exists());
    }
}

#[test]
fn archive_symlink_and_corrupt_payload_do_not_touch_existing_files() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::create_dir(r.join("out")).unwrap();
    fs::write(r.join("out/keep"), "original").unwrap();
    {
        let mut z = zip::ZipWriter::new(File::create(r.join("symlink.zip")).unwrap());
        z.add_symlink(
            "escape",
            "../outside",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        z.finish().unwrap();
    }
    assert!(extract_archive(r, "symlink.zip", "out").is_err());
    assert!(!r.join("out/escape").exists());
    // Stored member corruption is detected by CRC while staging, not after
    // exposing the earlier valid member in the destination.
    {
        let mut z = zip::ZipWriter::new(File::create(r.join("corrupt.zip")).unwrap());
        for (name, data) in [
            ("first", "valid-first"),
            ("second", "unique-corrupt-payload"),
        ] {
            z.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            z.write_all(data.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    let mut bytes = fs::read(r.join("corrupt.zip")).unwrap();
    let at = bytes
        .windows(22)
        .position(|b| b == b"unique-corrupt-payload")
        .unwrap();
    bytes[at] ^= 1;
    fs::write(r.join("corrupt.zip"), bytes).unwrap();
    assert!(extract_archive(r, "corrupt.zip", "out").is_err());
    assert!(!r.join("out/first").exists());
    assert!(!r.join("out/second").exists());
    assert_eq!(fs::read(r.join("out/keep")).unwrap(), b"original");
}
#[test]
fn image_decode_and_bounds() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    let img = image::RgbaImage::from_pixel(2, 3, image::Rgba([255, 0, 0, 255]));
    img.save(r.join("image.png")).unwrap();
    let decoded = read_image(r, "image.png").unwrap();
    assert_eq!(
        (decoded.width, decoded.height, decoded.rgba.len()),
        (2, 3, 24)
    );
    fs::write(r.join("bad.png"), "invalid").unwrap();
    assert!(read_image(r, "bad.png").is_err());
    fs::write(r.join("huge.png"), vec![0; MAX_IMAGE_BYTES as usize + 1]).unwrap();
    assert!(read_image(r, "huge.png").is_err());
    for (name, svg) in [
        (
            "ok.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="3"><rect width="2" height="3" fill="red"/></svg>"#,
        ),
        (
            "big.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="100000"/>"#,
        ),
    ] {
        fs::write(r.join(name), svg).unwrap();
    }
    assert!(read_image(r, "ok.svg").is_ok());
    assert!(read_image(r, "big.svg").is_err());
    assert!(dimensions(8192, 8192).is_err());
}
#[test]
fn passive_thumbnail_reuses_sandbox_decode_and_preserves_aspect_alpha() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    image::RgbaImage::from_pixel(320, 160, image::Rgba([200, 40, 100, 128]))
        .save(r.join("wide.png"))
        .unwrap();
    let i = read_thumbnail(r, "wide.png").unwrap();
    assert_eq!((i.width, i.height), (96, 48));
    assert!(i
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == [200, 40, 100, 128]));
    image::RgbaImage::from_pixel(12, 8, image::Rgba([40, 80, 120, 255]))
        .save(r.join("still.gif"))
        .unwrap();
    let gif = read_thumbnail(r, "still.gif").unwrap();
    assert_eq!((gif.width, gif.height), (12, 8));
    fs::write(r.join("bad.png"), b"invalid").unwrap();
    assert!(read_thumbnail(r, "bad.png").is_err());
    fs::write(r.join("outside.svg"),r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="3"><image href="file:///etc/passwd"/></svg>"#).unwrap();
    assert!(read_thumbnail(r, "outside.svg").is_err());
    fs::write(
        r.join("huge.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="9000" height="9000"/>"#,
    )
    .unwrap();
    assert!(read_thumbnail(r, "huge.svg").is_err());
    assert!(read_thumbnail(r, "../outside.png").is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(r.join("wide.png"), r.join("link.png")).unwrap();
        assert!(read_thumbnail(r, "link.png").is_err());
    }
}

#[cfg(unix)]
#[test]
fn dangling_destinations_are_entries_not_overwritable_holes() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::write(r.join("source"), b"source payload").unwrap();
    std::os::unix::fs::symlink("missing", r.join("dangling")).unwrap();
    assert!(rename(r, "source", "dangling").is_err());
    assert_eq!(
        fs::read_link(r.join("dangling")).unwrap(),
        Path::new("missing")
    );
    assert!(!r.join("missing").exists());
    assert_eq!(fs::read(r.join("source")).unwrap(), b"source payload");
    // Collision suffixes include dangling links, in both copy and upload.
    fs::create_dir(r.join("out")).unwrap();
    std::os::unix::fs::symlink("missing", r.join("out/source")).unwrap();
    copy_move(r, &["source".into()], "out", false).unwrap();
    upload_many(r, "out", &[r.join("source").to_string_lossy().into_owned()]).unwrap();
    assert!(fs::symlink_metadata(r.join("out/source"))
        .unwrap()
        .is_symlink());
    assert_eq!(
        fs::read(r.join("out/source (1)")).unwrap(),
        b"source payload"
    );
    assert_eq!(
        fs::read(r.join("out/source (2)")).unwrap(),
        b"source payload"
    );
    std::os::unix::fs::symlink("missing", r.join("existing.zip")).unwrap();
    assert!(make_archive(r, &["source".into()], "", "existing".into()).is_err());
    assert!(fs::symlink_metadata(r.join("existing.zip"))
        .unwrap()
        .is_symlink());
}

/// ZIP64 EOCD, including extensible sector; no allocation proportional to size.
fn zip64_record(count: u64, directory_size: u64, offset: u64, extension: u64) -> Vec<u8> {
    let mut v = b"PK\x06\x06".to_vec();
    v.extend((44 + extension).to_le_bytes());
    v.extend(45u16.to_le_bytes());
    v.extend(45u16.to_le_bytes());
    v.extend([0; 8]);
    v.extend(count.to_le_bytes());
    v.extend(count.to_le_bytes());
    v.extend(directory_size.to_le_bytes());
    v.extend(offset.to_le_bytes());
    v
}
fn zip64_ending(position: u64) -> Vec<u8> {
    let mut v = b"PK\x06\x07".to_vec();
    v.extend(0u32.to_le_bytes());
    v.extend(position.to_le_bytes());
    v.extend(1u32.to_le_bytes());
    v.extend(b"PK\x05\x06");
    v.extend([0; 4]);
    v.extend([255; 12]);
    v.extend([0; 2]);
    v
}

#[test]
fn small_zip64_extensions_and_comments_supported_with_checked_bounds() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    let mut z = zip::ZipWriter::new(File::create(r.join("small.zip")).unwrap());
    z.start_file(
        "file",
        zip::write::SimpleFileOptions::default().large_file(true),
    )
    .unwrap();
    z.write_all(b"small ZIP64 payload").unwrap();
    z.finish().unwrap();
    let original = fs::read(r.join("small.zip")).unwrap();
    let at = original
        .windows(4)
        .rposition(|b| b == b"PK\x05\x06")
        .unwrap();
    let size = u32::from_le_bytes(original[at + 12..at + 16].try_into().unwrap()) as u64;
    let offset = u32::from_le_bytes(original[at + 16..at + 20].try_into().unwrap()) as u64;
    for extension in [0, 12, MAX_ZIP64_EXTENSION_BYTES] {
        let mut bytes = original[..at].to_vec();
        bytes.extend(zip64_record(1, size, offset, extension));
        bytes.resize(bytes.len() + extension as usize, 0);
        bytes.extend(zip64_ending(at as u64));
        // Maximum legal EOCD32 comment also remains bounded and supported.
        let end = bytes.len();
        bytes[end - 2..].copy_from_slice(&u16::MAX.to_le_bytes());
        bytes.resize(bytes.len() + u16::MAX as usize, b'x');
        fs::write(r.join("zip64.zip"), &bytes).unwrap();
        let out = tempfile::tempdir_in(r).unwrap();
        extract_archive(
            r,
            "zip64.zip",
            out.path().file_name().unwrap().to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(
            fs::read(out.path().join("file")).unwrap(),
            b"small ZIP64 payload"
        );
        // Checked arithmetic and physical bounds: underflow, overflow, and
        // mismatched record length must reject before entering the ZIP parser.
        for bad_size in [0, 43, u64::MAX, 45 + extension] {
            let mut bad = bytes.clone();
            bad[at + 4..at + 12].copy_from_slice(&bad_size.to_le_bytes());
            fs::write(r.join("bad64.zip"), bad).unwrap();
            assert!(extract_archive(r, "bad64.zip", "").is_err());
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn hostile_media_memory_limited_subprocesses() {
    // Exact helper name + a child-only env key prevents recursive test runs.
    // RLIMIT_AS/CPU and timeout protect both CI and the developer's machine.
    for case in [
        "zip64",
        "zip64-fallback",
        "fill",
        "stroke",
        "nested",
        "referenced",
    ] {
        let output = std::process::Command::new("timeout")
            .args(["20s", "bash", "-c", "ulimit -c 0; ulimit -v 524288; ulimit -t 10; exec \"$1\" --exact \"$2\" --nocapture", "media-limit"])
            .arg(std::env::current_exe().unwrap())
            .arg("services::server::files::tests::hostile_media_subprocess_worker")
            .env("MC_FILES_HOSTILE_MEDIA_CHILD_5A", case)
            .output().unwrap();
        assert!(
            output.status.success(),
            "{case}: status={}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("bounded production error:"),
            "worker did not run: {stdout}"
        );
        println!("{case}: {stdout}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn hostile_media_subprocess_worker() {
    let Ok(case) = std::env::var("MC_FILES_HOSTILE_MEDIA_CHILD_5A") else {
        return;
    };
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    let error = if case.starts_with("zip64") {
        let extension = 1024 * 1024 * 1024;
        let mut f = File::create(r.join("bomb.zip")).unwrap();
        f.write_all(&zip64_record(0, 0, 0, extension)).unwrap();
        f.seek(SeekFrom::Start(56 + extension)).unwrap();
        f.write_all(&zip64_ending(0)).unwrap();
        assert_eq!(f.metadata().unwrap().len(), extension + 98);
        if case == "zip64-fallback" {
            // A superficially bounded but corrupt outer directory makes zip
            // backtrack. The original giant ZIP64 is now in its payload.
            let offset = f.stream_position().unwrap();
            f.write_all(&[0; 46]).unwrap();
            f.write_all(b"PK\x05\x06\0\0\0\0").unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&46u32.to_le_bytes()).unwrap();
            f.write_all(&(offset as u32).to_le_bytes()).unwrap();
            f.write_all(&0u16.to_le_bytes()).unwrap();
        }
        fs::create_dir(r.join("out")).unwrap();
        let error = extract_archive(r, "bomb.zip", "out").unwrap_err();
        assert!(
            error.contains(if case == "zip64" {
                "extensible data"
            } else {
                "metadata exceeds memory limit"
            }),
            "{error}"
        );
        assert_eq!(fs::read_dir(r.join("out")).unwrap().count(), 0);
        error
    } else {
        let shape = match case.as_str() {
            "fill" => r##"<rect width="16" height="16" fill="url(#p)"/>"##,
            "stroke" => r##"<path d="M1 1L15 15" fill="none" stroke="url(#p)"/>"##,
            "nested" => {
                r##"<g transform="translate(1 1)"><g><rect width="14" height="14" fill="url(#p)"/></g></g>"##
            }
            // Marker references become separate parsed subtrees/groups.
            "referenced" => {
                r##"<defs><marker id="m" overflow="visible" markerWidth="16" markerHeight="16"><rect width="16" height="16" fill="url(#p)"/></marker></defs><path d="M1 1L15 15" stroke="black" marker-end="url(#m)"/>"##
            }
            _ => panic!("unknown case"),
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><defs><pattern id="p" patternUnits="userSpaceOnUse" width="32768" height="32768"><rect width="1" height="1" fill="red"/></pattern></defs>{shape}</svg>"#
        );
        fs::write(r.join("pattern.svg"), &svg).unwrap();
        let error = read_image(r, "pattern.svg").err().unwrap();
        assert!(error.contains("pattern paints"), "{case}: {error}");
        assert_eq!(fs::read_to_string(r.join("pattern.svg")).unwrap(), svg);
        error
    };
    println!("bounded production error: {case}: {error}");
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines().filter(|s| s.starts_with("VmHWM:")) {
            println!("{line}");
        }
    }
}
