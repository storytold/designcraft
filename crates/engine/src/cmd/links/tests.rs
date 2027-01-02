use super::*;

fn png(w: u32, h: u32) -> Vec<u8> {
    designcraft_render::Rendered { width: w, height: h, pixels: vec![200u8; (w * h * 4) as usize] }.to_png()
}

/// The Links panel polls `links.list` twice a second: a linked image whose file keeps its size
/// and time is not read again (press-size images would otherwise be read whole on every poll).
/// A new time is read once; changed bytes show as modified; an update is remembered.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn unchanged_linked_images_are_not_read_again() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("dc-image-link-poll-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("photo.png");
    // Two valid images of the same byte length (a uniform fill compresses to the same size
    // whatever its value), so a change shows only in the bytes.
    let a = png(40, 40);
    let b = designcraft_render::Rendered { width: 40, height: 40, pixels: vec![100u8; 40 * 40 * 4] }.to_png();
    assert_eq!(a.len(), b.len(), "the test needs two files of one size");
    assert_ne!(a, b);
    std::fs::write(&path, &a).unwrap();
    // Unreadable: a status that reads the file would say missing.
    let readable = |on: bool| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(if on { 0o644 } else { 0o000 })).unwrap();
    // A time `secs` ago (a file changed in the last two seconds is always read).
    let touch = |secs: u64| {
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
    };
    touch(60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true})).unwrap();
    crate::cmd::native_links::wait(&mut s);
    let status = |s: &mut Session| {
        let l = s.execute("links.list", &json!({})).unwrap();
        l.as_array().unwrap().iter().find(|r| r.get("asset").is_some()).unwrap()["status"].as_str().unwrap().to_string()
    };

    // First poll reads and remembers; the second doesn't read.
    assert_eq!(status(&mut s), "ok");
    readable(false);
    if std::fs::read(&path).is_ok() {
        // Running as root: permissions don't stop reads, so this can't be observed.
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    assert_eq!(status(&mut s), "ok", "same size and time: not read");
    // Saved again unchanged (a new time): read once, then not again.
    readable(true);
    touch(30);
    assert_eq!(status(&mut s), "ok");
    readable(false);
    assert_eq!(status(&mut s), "ok", "the second poll doesn't read it");
    // Changed, same size, new time: modified — and remembered, not re-read.
    readable(true);
    std::fs::write(&path, &b).unwrap();
    touch(20);
    assert_eq!(status(&mut s), "modified");
    readable(false);
    assert_eq!(status(&mut s), "modified", "a modified answer is remembered too");
    // Updated: the document's bytes are the file's, so the next poll reads once and says ok.
    readable(true);
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    assert_eq!(status(&mut s), "ok");
    readable(false);
    assert_eq!(status(&mut s), "ok", "remembered after the update");
    // A different size needs no read at all.
    readable(true);
    std::fs::write(&path, png(41, 41)).unwrap();
    touch(10);
    readable(false);
    assert_eq!(status(&mut s), "modified", "size differs: decided from metadata");
    readable(true);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file's time `secs` ago (a file changed in the last two seconds is always read).
#[cfg(not(target_arch = "wasm32"))]
fn set_age(path: &Path, secs: u64) {
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
}

/// The size and time an image was loaded at are kept with it, so a file that still has them is
/// not read at all, also on the first check after a document is opened (nothing is remembered
/// yet then, and reading every link of a document on a network share takes minutes). The bytes
/// here differ from the file's on purpose: a status that read the file would say modified.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_linked_image_at_its_loaded_size_and_time_is_not_read() {
    let dir = std::env::temp_dir().join(format!("dc-image-link-loaded-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("photo.bin");
    std::fs::write(&path, b"file").unwrap();
    set_age(&path, 60);
    let loaded = crate::cmd::datamerge::fingerprint_of(&path).unwrap();
    let asset = |link_fingerprint| designcraft_doc::Asset {
        id: AssetId(1),
        link: Some(path.to_string_lossy().into_owned()),
        link_fingerprint,
        data: designcraft_doc::AssetData::embedded(b"data".to_vec()),
        ..Default::default()
    };
    let status = |a: &designcraft_doc::Asset| status_cached(a, None, &mut ImageChecks::default());

    assert_eq!(status(&asset(Some(loaded))), "ok", "the size and time it was loaded at: not read");
    // No fingerprint (a document from before they were kept) or another time: compared.
    assert_eq!(status(&asset(None)), "modified");
    assert_eq!(status(&asset(Some(Fingerprint { mtime: loaded.mtime - 60, ..loaded }))), "modified", "a new time alone is compared");
    // Bytes replaced without their fingerprint: it is of another size, so it isn't theirs.
    let swapped = designcraft_doc::Asset { data: designcraft_doc::AssetData::embedded(b"other bytes".to_vec()), ..asset(Some(loaded)) };
    assert_eq!(status(&swapped), "modified");
    // A time too recent to trust: another write in the same second would keep it.
    set_age(&path, 0);
    let recent = crate::cmd::datamerge::fingerprint_of(&path).unwrap();
    assert_eq!(status(&asset(Some(recent))), "modified");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file saved again unchanged, or copied, restored from a backup or checked out again, has a
/// new time and the same bytes: it stays OK (only a new size is conclusive), read once per new
/// time. The fingerprint is saved with the document, so every link of a copied project folder
/// would otherwise show Modified.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_graphic_rewritten_with_the_same_bytes_stays_ok() {
    let dir = std::env::temp_dir().join(format!("dc-link-touched-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("logo.png");
    let image = png(2, 2);
    let rewrite = |bytes: &[u8], age: u64| {
        std::fs::write(&path, bytes).unwrap();
        set_age(&path, age);
    };
    rewrite(&image, 300);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let aid = AssetId(s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap()["asset"].as_u64().unwrap());
    crate::cmd::native_links::wait(&mut s);
    rewrite(&image, 60);
    let a = s.doc().unwrap().doc.assets[&aid].clone();
    assert!(a.link_fingerprint.is_some());
    assert_ne!(a.link_fingerprint, crate::cmd::datamerge::fingerprint_of(&path), "the file has another time than when it was placed");
    let mut checks = ImageChecks::default();
    assert_eq!(status_cached(&a, None, &mut checks), "ok");
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");

    // One byte changed, same size, at a time not seen before: compared again.
    let mut changed = image.clone();
    if let Some(last) = changed.last_mut() {
        *last ^= 0xff;
    }
    rewrite(&changed, 120);
    assert_eq!(status_cached(&a, None, &mut checks), "modified");
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "modified");
    // Update remembers the file it read, so the next check needs no read.
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    let a = s.doc().unwrap().doc.assets[&aid].clone();
    assert_eq!(a.link_fingerprint, crate::cmd::datamerge::fingerprint_of(&path));
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The rows a UI shows while the files are checked on a worker thread come from the document
/// alone: no file is looked at, not even for its size, so a share that doesn't answer can't
/// hold them back.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn preview_rows_look_at_no_file() {
    let dir = std::env::temp_dir().join(format!("dc-link-preview-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (linked, embedded, gone) = (dir.join("linked.png"), dir.join("embedded.png"), dir.join("gone.png"));
    for (path, width) in [(&linked, 10), (&embedded, 11), (&gone, 12)] {
        std::fs::write(path, png(width, 10)).unwrap();
        set_age(path, 60);
    }
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let place = |s: &mut Session, path: &Path, x: u32| {
        let id = AssetId(s.execute("file.place", &json!({"path": path.to_string_lossy(), "x": x, "y": 72})).unwrap()["asset"].as_u64().unwrap());
        crate::cmd::native_links::wait(s);
        id
    };
    let ids = [place(&mut s, &linked, 72), place(&mut s, &embedded, 144), place(&mut s, &gone, 216)];
    s.execute("links.embed", &json!({"asset": ids[1].0})).unwrap();
    std::fs::remove_file(&gone).unwrap();
    let st = s.doc().unwrap();
    assert!(st.doc.assets[&ids[0]].link_fingerprint.is_some(), "a placed file is remembered by its size and time");
    let copy = &st.doc.assets[&ids[1]];
    assert_eq!(copy.storage, designcraft_doc::Storage::Embedded);
    assert!(copy.link.is_some() && copy.link_hash.is_some(), "embed keeps the link record for Unembed");
    let statuses = |rows: &[Value]| -> Vec<String> {
        ids.iter().map(|id| rows.iter().find(|r| r["asset"] == id.0).unwrap()["status"].as_str().unwrap().to_string()).collect()
    };

    let (preview, seen) = crate::io::touched(|| preview_document_links(&st.doc, &s.cache, None));
    assert!(seen.is_empty(), "the preview looked at {seen:?}");
    assert_eq!(statuses(&preview), ["checking", "embedded", "checking"]);

    // The check fills them in, with the rest of each row as in the preview.
    let checked = list_document_links(&st.doc, &s.cache, None, &mut LinkListChecks::default(), &AtomicBool::new(false)).unwrap();
    assert_eq!(statuses(&checked), ["ok", "embedded", "missing"]);
    let without_status = |rows: &[Value]| -> Vec<Value> {
        rows.iter()
            .cloned()
            .map(|mut row| {
                if let Some(row) = row.as_object_mut() {
                    row.remove("status");
                }
                row
            })
            .collect()
    };
    assert_eq!(without_status(&preview), without_status(&checked));
    assert_eq!(Value::Array(checked), s.execute("links.list", &json!({})).unwrap(), "the same rows as links.list");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The size and time kept with bytes read from a linked file vouch for them later only if the
/// file wasn't being written then: a file changed in the same second, or still being synced,
/// keeps its time and size, and a status trusting them would say OK for other bytes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_file_written_just_now_is_not_vouched_for_by_its_time() {
    let dir = std::env::temp_dir().join(format!("dc-link-settled-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("photo.png");
    let image = png(3, 3);
    std::fs::write(&path, &image).unwrap();
    let now = crate::cmd::datamerge::fingerprint_of(&path).unwrap();
    assert_eq!(loaded_fingerprint(Some(now), &image), None, "written in the last two seconds");
    set_age(&path, 60);
    let settled = crate::cmd::datamerge::fingerprint_of(&path).unwrap();
    assert_eq!(loaded_fingerprint(Some(settled), &image), Some(settled));
    assert_eq!(loaded_fingerprint(Some(settled), &image[1..]), None, "the file changed while it was read");
    assert_eq!(loaded_fingerprint(None, &image), None);

    // Placed while it is that recent, then replaced by other bytes of the same size at the same
    // time: the status reads the file instead of trusting the time.
    std::fs::write(&path, &image).unwrap();
    let written = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let aid = AssetId(s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap()["asset"].as_u64().unwrap());
    crate::cmd::native_links::wait(&mut s);
    let kept = s.doc().unwrap().doc.assets[&aid].link_fingerprint.unwrap();
    assert_eq!((kept.size, kept.mtime), (image.len() as u64, UNVERIFIED_MTIME), "the time can't vouch for the bytes");
    let mut other = image.clone();
    if let Some(last) = other.last_mut() {
        *last ^= 0xff;
    }
    std::fs::write(&path, &other).unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(written).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "modified");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A check on a worker thread is told to stop when its document is no longer the one shown: it
/// ends before the next file instead of asking a share that doesn't answer about hundreds more.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_stopped_check_looks_at_no_further_file() {
    let dir = std::env::temp_dir().join(format!("dc-link-stop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for (name, x) in [("a.png", 72), ("b.png", 144)] {
        let path = dir.join(name);
        std::fs::write(&path, png(x, 10)).unwrap();
        s.execute("file.place", &json!({"path": path.to_string_lossy(), "x": x, "y": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
    }
    let st = s.doc().unwrap();
    let mut checks = LinkListChecks::default();

    let stop = AtomicBool::new(true);
    let (rows, seen) = crate::io::touched(|| list_document_links(&st.doc, &s.cache, None, &mut checks, &stop));
    assert_eq!(rows, None);
    assert!(seen.is_empty(), "a stopped check looked at {seen:?}");

    stop.store(false, Ordering::Relaxed);
    assert_eq!(list_document_links(&st.doc, &s.cache, None, &mut checks, &stop).map(|rows| rows.len()), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A copied or restored project folder gives every linked file a new time. The check then
/// compares the bytes, and what it found is kept with the document, so neither later checks nor
/// the next session read the file again. The document isn't marked as changed by that.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_file_found_unchanged_by_its_bytes_is_remembered_with_the_document() {
    let dir = std::env::temp_dir().join(format!("dc-link-remember-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("photo.png");
    std::fs::write(&path, png(4, 4)).unwrap();
    set_age(&path, 300);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let aid = AssetId(s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap()["asset"].as_u64().unwrap());
    crate::cmd::native_links::wait(&mut s);
    s.execute("file.saveAs", &json!({"path": dir.join("doc.designcraft").to_string_lossy()})).unwrap();
    assert!(!s.doc().unwrap().is_dirty());
    set_age(&path, 60);
    let file = crate::cmd::datamerge::fingerprint_of(&path).unwrap();
    let check = |s: &Session, checks: &mut LinkListChecks| {
        let st = s.doc().unwrap();
        let rows = list_document_links(&st.doc, &s.cache, st.path.as_deref().map(Path::new), checks, &AtomicBool::new(false)).unwrap();
        (rows[0]["status"].as_str().unwrap().to_string(), checks.take_verified())
    };

    // Read once and found unchanged; found again from what the check remembers.
    let mut checks = LinkListChecks::default();
    assert_eq!(check(&s, &mut checks), ("ok".to_string(), vec![(aid, file)]));
    assert_eq!(checks.len(), 1);
    assert_eq!(check(&s, &mut checks), ("ok".to_string(), vec![(aid, file)]));

    // Not for another document state, another size, or a graphic that isn't linked.
    let checked = s.doc().unwrap().doc.clone();
    let other = Arc::new((*checked).clone());
    assert_eq!(remember_link_files(&mut s, &other, &[(aid, file)]), 0);
    assert_eq!(remember_link_files(&mut s, &checked, &[(aid, Fingerprint { size: file.size + 1, ..file })]), 0);
    assert_eq!(remember_link_files(&mut s, &checked, &[(AssetId(u64::MAX), file)]), 0);
    assert!(Arc::ptr_eq(&s.doc().unwrap().doc, &checked), "nothing kept, nothing changed");

    assert_eq!(remember_link_files(&mut s, &checked, &[(aid, file)]), 1);
    let st = s.doc().unwrap();
    assert_eq!(st.doc.assets[&aid].link_fingerprint, Some(file));
    assert!(!st.is_dirty(), "a saved document stays saved");
    let kept = s.doc().unwrap().doc.clone();
    assert_eq!(remember_link_files(&mut s, &kept, &[(aid, file)]), 0, "already kept");
    // The next check, with nothing remembered (another session), reads nothing and has nothing new.
    assert_eq!(check(&s, &mut LinkListChecks::default()), ("ok".to_string(), vec![]));

    // What one worker remembers goes to the next.
    let mut pooled = LinkListChecks::default();
    assert!(pooled.is_empty());
    pooled.absorb(checks);
    assert_eq!(pooled.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A linked file's size is the document's choice, so a link is read under a cap (#1596).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_linked_file_over_the_cap_is_refused_instead_of_read() {
    let dir = std::env::temp_dir().join(format!("dc-link-cap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.png");
    let bytes = png(40, 40);
    std::fs::write(&path, &bytes).unwrap();

    // Under the cap the file is read and measured as before.
    let (read, px) = reload_capped(&path, bytes.len() as u64).expect("a file within the cap is read");
    assert_eq!((read.len(), px), (bytes.len(), (40, 40)));

    // Over it the file is refused by name, and the error says what the limit is.
    let err = reload_capped(&path, (bytes.len() - 1) as u64).expect_err("a file over the cap is refused");
    let msg = err.to_string();
    assert!(msg.contains("big.png") && msg.contains("larger than"), "the error names the file and the limit: {msg}");

    // Size check catches oversized files from metadata before reading the payload.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&path).is_err() {
            let err = reload_capped(&path, (bytes.len() - 1) as u64).expect_err("metadata check refuses oversized file without reading it");
            assert!(err.to_string().contains("larger than"), "{err}");
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    // The real cap is the one Storage::Linked uses, so an ordinary graphic still loads.
    assert!(reload(&path).is_ok(), "a normal linked graphic is unaffected");
    let _ = std::fs::remove_dir_all(&dir);
}

fn pdf(sizes: &[(u32, u32)]) -> Vec<u8> {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": sizes.len(), "facingPages": false})).unwrap();
    for (i, (width, height)) in sizes.iter().enumerate() {
        s.execute("layout.pageSize", &json!({"pages": [i + 1], "width": width, "height": height})).unwrap();
    }
    let result = s.execute("file.exportPdf", &json!({})).unwrap();
    super::super::file::base64_decode(result["base64"].as_str().unwrap())
}

#[test]
fn anchored_image_lists_its_page_and_resolution() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    let r = s
        .execute("frame.create", &json!({"spread": 1, "rect": [72, 72, 400, 400], "content": "text", "text": "Before after and more words."}))
        .unwrap();
    let sid = s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    let placed = s
        .execute(
            "file.place",
            &json!({"base64": super::super::file::base64_encode(&png(10, 10)), "name": "dot.png", "x": 450, "y": 450, "width": 36}),
        )
        .unwrap();
    let id = placed["id"].as_u64().unwrap();
    let before = s.execute("links.list", &json!({})).unwrap();
    assert_eq!(before[0]["uses"][0]["ppi"], 20.0);
    s.execute("anchored.insert", &json!({"ids": [id], "story": sid.0, "pos": 7})).unwrap();
    let list = s.execute("links.list", &json!({})).unwrap();
    let uses = list[0]["uses"].as_array().unwrap();
    assert_eq!(uses.len(), 1, "anchored image must have one use: {list}");
    assert_eq!(uses[0]["page"], "2");
    assert_eq!(uses[0]["ppi"], 20.0);
}

/// `links.list` finds each placement's page and size in one walk over the spreads: a later page
/// of a later spread, a placement whose group moves it onto another page and scales it, and a
/// parent-spread placement, which is on no page.
#[test]
fn placements_list_their_page_through_spreads_and_groups() {
    use designcraft_doc::{Content, Item, Shape, SpreadRef};
    use designcraft_geom::{Affine, PathData};
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
    let placed = s
        .execute("file.place", &json!({"base64": super::super::file::base64_encode(&png(10, 10)), "name": "dot.png", "x": 72, "y": 72, "width": 36}))
        .unwrap();
    let id = ItemId(placed["id"].as_u64().unwrap());
    let ids = s
        .edit(|d, _| {
            let loc = d.find(id).unwrap();
            let img = d.spread_mut(loc.spread).unwrap().items.remove(loc.path[0]);
            let sp = &d.spreads[1];
            assert_eq!(sp.pages.len(), 2, "the test needs a two-page spread");
            let (left, right) = (sp.pages[0].clone(), sp.pages[1].clone());
            // A copy of the image with its centre at spread x `x`.
            let at = |x: f64, d: &mut designcraft_doc::Document| {
                let mut it = (*img).clone();
                it.id = ItemId(d.alloc());
                let c = it.bounds().center();
                it.xf = Affine::translate((x - c.x, 0.0)) * it.xf;
                it
            };
            // On the right page of the second spread.
            let right_page = at(right.x + right.width / 2.0, d);
            // Its own bounds are on the left page; its group moves it onto the right page and
            // doubles its size.
            let inner = at(left.x + left.width / 4.0, d);
            let mut group = Item::new(ItemId(d.alloc()), inner.layer, Shape::Group, PathData::default());
            let c = inner.bounds().center();
            group.xf = Affine::translate((right.x + right.width / 2.0, c.y)) * Affine::scale(2.0) * Affine::translate((-c.x, -c.y));
            let inner_id = inner.id;
            group.content = Content::Group { items: vec![Arc::new(inner)] };
            let on_parent = at(left.x + left.width / 2.0, d);
            let ids = (right_page.id, inner_id, on_parent.id);
            d.spread_mut(SpreadRef::Doc(1)).unwrap().items.push(Arc::new(right_page));
            d.spread_mut(SpreadRef::Doc(1)).unwrap().items.push(Arc::new(group));
            d.spread_mut(SpreadRef::Parent(0)).unwrap().items.push(Arc::new(on_parent));
            Ok(ids)
        })
        .unwrap();
    let list = s.execute("links.list", &json!({})).unwrap();
    let uses = list[0]["uses"].as_array().unwrap();
    let find = |id: ItemId| uses.iter().find(|u| u["id"] == id.0).unwrap_or_else(|| panic!("{} not listed: {list}", id.0));
    let (right_page, grouped, on_parent) = (find(ids.0), find(ids.1), find(ids.2));
    let page_of = |u: &Value| u["page"].as_str().unwrap().parse::<usize>().unwrap();
    assert!(page_of(right_page) > 2, "a later page of a later spread: {right_page}");
    assert_eq!(page_of(grouped), page_of(right_page), "the group moves it onto that page: {grouped}");
    assert!(grouped["ppi"].as_f64().unwrap() < right_page["ppi"].as_f64().unwrap(), "shown larger, so fewer ppi: {list}");
    assert!(on_parent["page"].is_null(), "a parent spread has no page: {on_parent}");
}

#[test]
fn eps_web_exports_convert_tiff_and_skip_bad_used_assets() {
    use std::io::Read;
    let bytes = super::super::file::eps_place_tests::tiff_eps();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let placed = s.execute("file.place", &json!({"base64":super::super::file::base64_encode(&bytes),"name":"logo.eps"})).unwrap();
    let aid = AssetId(placed["asset"].as_u64().unwrap());
    let before = s.doc().unwrap().doc.clone();
    let html = s.execute("file.exportHtml", &json!({})).unwrap();
    let encoded = html["text"].as_str().unwrap().split("data:image/png;base64,").nth(1).unwrap().split('"').next().unwrap();
    let png = super::super::file::base64_decode(encoded);
    assert!(png.starts_with(b"\x89PNG"));
    assert_eq!(designcraft_render::image_size(&png), Some((2, 2)));
    assert_eq!(designcraft_render::decode_pixmap(&png).unwrap().data()[0], designcraft_render::decode_pixmap(&bytes).unwrap().data()[0]);
    let result = s.execute("file.exportEpub", &json!({})).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(super::super::file::base64_decode(result["base64"].as_str().unwrap()))).unwrap();
    let mut image = Vec::new();
    z.by_name(&format!("OEBPS/images/logo-{}.png", aid.0)).unwrap().read_to_end(&mut image).unwrap();
    assert_eq!(image, png);
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf").unwrap().read_to_string(&mut opf).unwrap();
    assert!(opf.contains("media-type=\"image/png\""));
    assert!(!opf.contains("image/tiff"));
    assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    s.edit(|d, _| {
        Arc::make_mut(d.assets.get_mut(&aid).unwrap()).data = designcraft_doc::AssetData::embedded(b"%!PS-Adobe-3.0 EPSF-3.0\n%%EOF\n".to_vec());
        Ok(())
    })
    .unwrap();
    let before = s.doc().unwrap().doc.clone();
    for command in ["file.exportHtml", "file.exportEpub"] {
        let result = s.execute(command, &json!({})).unwrap();
        assert_eq!(result["warnings"].as_array().unwrap().len(), 1, "{command}");
        if command == "file.exportHtml" {
            assert!(!result["text"].as_str().unwrap().contains("<img "));
        }
    }
    assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    s.execute("edit.clear", &json!({})).unwrap();
    assert!(s.doc().unwrap().doc.assets.contains_key(&aid));
    for command in ["file.exportHtml", "file.exportEpub"] {
        let result = s.execute(command, &json!({})).unwrap();
        assert!(result["warnings"].as_array().unwrap().is_empty(), "unused EPS: {command}");
    }
}

#[test]
fn eps_status_tracks_source_bytes_across_save_update_relink_and_embed() {
    let dir = std::env::temp_dir().join(format!("dc-eps-status-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("logo.eps");
    let first = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 20 10\n0 0 0 setrgbcolor\n%%EOF\n";
    let changed = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 20 10\n1 0 0 setrgbcolor\n%%EOF\n";
    assert_eq!(first.len(), changed.len());
    assert_eq!(designcraft_images::eps_proxy(first), designcraft_images::eps_proxy(changed), "same preview, different source");
    std::fs::write(&path, first).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let aid = AssetId(s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap()["asset"].as_u64().unwrap());
    crate::cmd::native_links::wait(&mut s);
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    let before = s.doc().unwrap().doc.clone();
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 0);
    assert!(Arc::ptr_eq(&s.doc().unwrap().doc, &before), "unchanged EPS must not create an edit");
    let saved = designcraft_format::save(&before).unwrap();
    let reopened = designcraft_format::load(&saved).unwrap();
    assert_eq!(reopened.assets[&aid].data.load().unwrap().as_slice(), first);
    let mut s = Session::new();
    s.add_document(crate::DocState::new(reopened, None));
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    std::fs::write(&path, changed).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "modified");
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    assert_eq!(s.doc().unwrap().doc.assets[&aid].data.load().unwrap().as_slice(), changed);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "missing");
    let replacement = dir.join("replacement.eps");
    std::fs::write(&replacement, changed).unwrap();
    s.execute("links.relink", &json!({"asset": aid.0, "path": replacement.to_string_lossy()})).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "missing");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    s.execute("links.embed", &json!({"asset": aid.0})).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "embedded");
    std::fs::remove_file(&replacement).unwrap();
    let embedded = designcraft_format::load(&designcraft_format::save(&s.doc().unwrap().doc).unwrap()).unwrap();
    // The asset is embedded, so no link is followed and the document is irrelevant.
    assert_eq!(status_cached(&embedded.assets[&aid], None, &mut Default::default()), "embedded");
    assert_eq!(embedded.assets[&aid].data.load().unwrap().as_slice(), changed);
    assert!(designcraft_render::decode_pixmap(&embedded.assets[&aid].data.load().unwrap()).is_some());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn relink_one_placement_is_atomic_reuses_assets_and_cleans_orphans() {
    let tmp = TempDir::new("placement-relink");
    let dir = &tmp.0;
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    let c = dir.join("c.png");
    std::fs::write(&a, png(10, 10)).unwrap();
    std::fs::write(&b, png(20, 10)).unwrap();
    std::fs::write(&c, png(30, 10)).unwrap();

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let first = s.execute("file.place", &json!({"path": a.to_string_lossy(), "x": 72, "y": 72, "width": 72})).unwrap();
    let second = s.execute("file.place", &json!({"path": a.to_string_lossy(), "x": 180, "y": 72, "width": 72})).unwrap();
    let first_id = ItemId(first["id"].as_u64().unwrap());
    let second_id = ItemId(second["id"].as_u64().unwrap());

    let shared = s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset;
    assert_eq!(s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset, shared);
    assert_eq!(s.doc().unwrap().doc.assets.len(), 1);
    let before_second = s.doc().unwrap().doc.item(second_id).unwrap().clone();

    // A failed file read is atomic: no asset/id split and no placement change.
    let missing = dir.join("missing.png");
    assert!(s.execute("links.relink", &json!({"item": second_id.0, "path": missing.to_string_lossy()})).is_err());
    assert_eq!(s.doc().unwrap().doc.assets.len(), 1);
    assert_eq!(s.doc().unwrap().doc.item(second_id).unwrap(), &before_second);

    let relinked = s.execute("links.relink", &json!({"item": second_id.0, "path": b.to_string_lossy()})).unwrap();
    let replacement = AssetId(relinked["asset"].as_u64().unwrap());
    assert_ne!(replacement, shared);
    assert_eq!(relinked["warnings"], json!([]));
    assert_eq!(s.doc().unwrap().doc.assets.len(), 2);
    assert_eq!(s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset, shared, "the first placement keeps A");
    assert_eq!(s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset, replacement, "only the second placement changes");

    // The frame and the placement's fitting stay the same; only the asset, and the graphic's size and
    // transform under the relink size rule (tested on its own), change.
    let mut after_second = s.doc().unwrap().doc.item(second_id).unwrap().clone();
    let Content::Graphic(before_graphic) = &before_second.content else { panic!("the placed item is a graphic") };
    let Content::Graphic(after_graphic) = &mut after_second.content else { panic!("the placed item must remain a graphic") };
    after_graphic.asset = shared;
    after_graphic.size = before_graphic.size;
    after_graphic.xf = before_graphic.xf;
    assert_eq!(after_second, before_second);

    let go = s.execute("links.goTo", &json!({"item": second_id.0})).unwrap();
    assert_eq!(go["ids"], json!([second_id.0]), "placement Go To selects only that item");

    // After the first split, B has one placement, so relinking that placement to C keeps
    // the same asset id and changes only the source held by that asset.
    let c_result = s.execute("links.relink", &json!({"item": second_id.0, "path": c.to_string_lossy()})).unwrap();
    let c_asset = AssetId(c_result["asset"].as_u64().unwrap());
    assert_eq!(c_asset, replacement);
    assert_eq!(s.doc().unwrap().doc.assets.len(), 2, "A + the in-place C replacement");
    assert_eq!(s.doc().unwrap().doc.assets[&replacement].link.as_deref(), c.to_str());

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset, replacement);
    assert_eq!(s.doc().unwrap().doc.assets[&replacement].link.as_deref(), b.to_str(), "undo restores B in the same asset id");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset, shared, "undo restores the shared source");
    assert_eq!(s.doc().unwrap().doc.assets.len(), 1, "undo removes the split asset");

    // If the target file already exists as another asset, placement relink reuses that asset id.
    let third = s.execute("file.place", &json!({"path": b.to_string_lossy(), "x": 280, "y": 72, "width": 72})).unwrap();
    let third_id = ItemId(third["id"].as_u64().unwrap());
    let existing_b = s.doc().unwrap().doc.item(third_id).and_then(Item::graphic).unwrap().asset;
    let reused = s.execute("links.relink", &json!({"item": second_id.0, "path": b.to_string_lossy()})).unwrap();
    assert_eq!(AssetId(reused["asset"].as_u64().unwrap()), existing_b);
    assert_eq!(s.doc().unwrap().doc.assets.len(), 2, "A and the reused B asset");

    // Relinking A's last placement to B as well leaves A unused: it is removed, and undo brings it back.
    s.execute("links.relink", &json!({"item": first_id.0, "path": b.to_string_lossy()})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset, existing_b, "the existing B asset is reused");
    assert!(!s.doc().unwrap().doc.assets.contains_key(&shared), "the now-unused A asset is removed");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset, shared);
    assert!(s.doc().unwrap().doc.assets.contains_key(&shared), "undo restores the removed source asset");
}

/// A placement relinked to a flat raster loses its layer options; the other placements of the
/// old file keep theirs.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn relink_one_placement_to_flat_raster_clears_only_its_layer_options() {
    let tmp = TempDir::new("placement-layers");
    let dir = &tmp.0;
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, png(10, 10)).unwrap();
    std::fs::write(&b, png(20, 10)).unwrap();

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let first = ItemId(s.execute("file.place", &json!({"path": a.to_string_lossy(), "x": 72, "y": 72})).unwrap()["id"].as_u64().unwrap());
    let second = ItemId(s.execute("file.place", &json!({"path": a.to_string_lossy(), "x": 180, "y": 72})).unwrap()["id"].as_u64().unwrap());
    for id in [first, second] {
        let mut g = s.doc().unwrap().doc.item(id).and_then(Item::graphic).unwrap().clone();
        g.layer_options = Some(Box::default());
        Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id).unwrap().content = Content::Graphic(g);
    }

    s.execute("links.relink", &json!({"item": second.0, "path": b.to_string_lossy()})).unwrap();
    let layers = |s: &Session, id| s.doc().unwrap().doc.item(id).and_then(Item::graphic).unwrap().layer_options.is_some();
    assert!(!layers(&s, second), "the relinked placement drops its layer options");
    assert!(layers(&s, first), "the other placement keeps its layer options");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn link_commands_reject_conflicting_and_invalid_item_targets() {
    let tmp = TempDir::new("invalid-target");
    let dir = &tmp.0;
    let path = dir.join("a.png");
    std::fs::write(&path, png(10, 10)).unwrap();

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let frame = ItemId(s.execute("frame.create", &json!({"rect": [72, 72, 144, 144]})).unwrap()["id"].as_u64().unwrap());
    let placed = s.execute("file.place", &json!({"path": path.to_string_lossy(), "x": 180, "y": 72})).unwrap();
    let graphic = ItemId(placed["id"].as_u64().unwrap());
    let aid = s.doc().unwrap().doc.item(graphic).and_then(Item::graphic).unwrap().asset;

    let file = path.to_string_lossy().to_string();
    let e = s.execute("links.relink", &json!({"path": file})).unwrap_err().to_string();
    assert!(e.contains("give exactly one of asset, item or story"), "{e}");
    let e = s.execute("links.relink", &json!({"asset": aid.0, "item": graphic.0, "path": file})).unwrap_err().to_string();
    assert!(e.contains("mutually exclusive"), "{e}");
    let e = s.execute("links.relink", &json!({"item": frame.0, "path": file})).unwrap_err().to_string();
    assert!(e.contains("not a placed graphic"), "{e}");

    let mut broken = s.doc().unwrap().doc.item(graphic).unwrap().graphic().unwrap().clone();
    broken.asset = AssetId(999_999);
    Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(graphic).unwrap().content = Content::Graphic(broken);
    let e = s.execute("links.relink", &json!({"item": graphic.0, "path": file})).unwrap_err().to_string();
    assert!(e.contains("missing asset"), "{e}");
}

#[test]
fn eps_legacy_preview_document_is_upgraded_by_update() {
    let dir = std::env::temp_dir().join(format!("dc-eps-legacy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("logo.eps");
    let source = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 20 10\n%%EOF\n";
    std::fs::write(&path, source).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let aid = AssetId(s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap()["asset"].as_u64().unwrap());
    crate::cmd::native_links::wait(&mut s);
    let proxy = designcraft_images::eps_proxy(source).unwrap().0;
    // A document saved before linked storage: the preview embedded, a link without a hash.
    s.edit(|d, _| {
        let a = Arc::make_mut(d.assets.get_mut(&aid).unwrap());
        a.data = designcraft_doc::AssetData::embedded(proxy);
        a.mime = "image/png".into();
        a.storage = designcraft_doc::Storage::Embedded;
        a.link_hash = None;
        a.proxy = None;
        Ok(())
    })
    .unwrap();
    let old = designcraft_format::load(&designcraft_format::save(&s.doc().unwrap().doc).unwrap()).unwrap();
    let mut s = Session::new();
    s.add_document(crate::DocState::new(old, None));
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    assert_eq!(s.doc().unwrap().doc.assets[&aid].data.load().unwrap().as_slice(), source);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(designcraft_render::decode_pixmap(&s.doc().unwrap().doc.assets[&aid].data.load().unwrap()).is_some(), "old preview remains renderable");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn eps_source_exports_preview_to_pdf_html_and_epub_without_editing_document() {
    use hayro_syntax::object::Name;
    use std::io::Read;

    let source = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 20 10\n%%EOF\n";
    let proxy = designcraft_images::eps_proxy(source).unwrap().0;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let aid = AssetId(
        s.execute("file.place", &json!({"base64": super::super::file::base64_encode(source), "name": "logo.eps"})).unwrap()["asset"]
            .as_u64()
            .unwrap(),
    );
    // A document retaining the original EPS rather than the legacy preview-only asset.
    s.edit(|d, _| {
        let a = Arc::make_mut(d.assets.get_mut(&aid).unwrap());
        a.data = designcraft_doc::AssetData::embedded(source.to_vec());
        a.mime = "application/postscript".into();
        Ok(())
    })
    .unwrap();
    let before = s.doc().unwrap().doc.clone();
    let result = s.execute("file.exportPdf", &json!({})).unwrap();
    assert!(result["warnings"].as_array().unwrap().is_empty(), "{:?}", result["warnings"]);
    let pdf = hayro_syntax::Pdf::new(super::super::file::base64_decode(result["base64"].as_str().unwrap())).unwrap();
    assert_eq!(
        pdf.objects()
            .into_iter()
            .filter_map(|o| o.into_stream())
            .filter(|st| st.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
            .count(),
        1
    );
    let result = s.execute("file.exportHtml", &json!({})).unwrap();
    let encoded = result["text"].as_str().unwrap().split("data:image/png;base64,").nth(1).unwrap().split('"').next().unwrap();
    assert_eq!(super::super::file::base64_decode(encoded), proxy);
    let result = s.execute("file.exportEpub", &json!({})).unwrap();
    let bytes = super::super::file::base64_decode(result["base64"].as_str().unwrap());
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut image = Vec::new();
    archive.by_name(&format!("OEBPS/images/logo-{}.png", aid.0)).unwrap().read_to_end(&mut image).unwrap();
    assert_eq!(image, proxy);
    let mut opf = String::new();
    archive.by_name("OEBPS/content.opf").unwrap().read_to_string(&mut opf).unwrap();
    assert!(opf.contains("media-type=\"image/png\""));
    assert!(!opf.contains("application/postscript"));
    assert!(Arc::ptr_eq(&s.doc().unwrap().doc, &before), "exports must leave the source document intact");
    assert_eq!(before.assets[&aid].data.load().unwrap().as_slice(), source);
}

#[test]
fn eps_relink_update_and_folder_relink_retain_source() {
    let dir = std::env::temp_dir().join(format!("dc-links-eps-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("new")).unwrap();
    let eps = |w: u32| format!("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 {w} 10\n%%EOF\n");
    let original = dir.join("original.eps");
    let replacement = dir.join("replacement.eps");
    std::fs::write(&original, eps(10)).unwrap();
    std::fs::write(&replacement, eps(30)).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.place", &json!({"path": original.to_string_lossy()})).unwrap();
    crate::cmd::native_links::wait(&mut s);
    let aid = s.doc().unwrap().doc.assets.keys().next().copied().unwrap();
    std::fs::write(&original, eps(20)).unwrap();
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    assert_eq!(s.doc().unwrap().doc.assets[&aid].pixels, Some((40, 20)));
    s.execute("links.relink", &json!({"asset": aid.0, "path": replacement.to_string_lossy()})).unwrap();
    let a = &s.doc().unwrap().doc.assets[&aid];
    assert_eq!(a.pixels, Some((60, 20)));
    assert_eq!(a.mime, "application/postscript");
    assert_eq!(a.data.load().unwrap().as_slice(), eps(30).as_bytes());
    let moved = dir.join("new").join("replacement.eps");
    std::fs::rename(&replacement, &moved).unwrap();
    assert_eq!(s.execute("links.relinkFolder", &json!({"dir": dir.join("new").to_string_lossy()})).unwrap()["relinked"], 1);
    assert_eq!(s.doc().unwrap().doc.assets[&aid].link.as_deref(), moved.to_str());
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "ok");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pdf_relink_and_update_preserve_selected_page_size() {
    let dir = std::env::temp_dir().join(format!("dc-links-pdf-size-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let original = dir.join("original.pdf");
    let replacement = dir.join("replacement.pdf");
    std::fs::write(&original, pdf(&[(10, 10), (20, 30)])).unwrap();
    std::fs::write(&replacement, pdf(&[(40, 40), (50, 60)])).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.place", &json!({"path": original.to_string_lossy(), "pdfPage": 2})).unwrap();
    crate::cmd::native_links::wait(&mut s);
    let aid = s.doc().unwrap().doc.assets.keys().next().copied().unwrap();
    s.execute("links.relink", &json!({"asset": aid.0, "path": replacement.to_string_lossy()})).unwrap();
    let a = &s.doc().unwrap().doc.assets[&aid];
    assert_eq!(a.page, 1);
    assert_eq!(a.pixels, Some((50, 60)));
    assert!(designcraft_render::render_pdf_page(&a.data.load().unwrap(), a.page as usize, 64).is_some());
    std::fs::write(&replacement, pdf(&[(70, 70), (80, 90)])).unwrap();
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    assert_eq!(s.doc().unwrap().doc.assets[&aid].pixels, Some((80, 90)));
    let raster = dir.join("replacement.png");
    std::fs::write(&raster, png(4, 5)).unwrap();
    s.execute("links.relink", &json!({"asset": aid.0, "path": raster.to_string_lossy()})).unwrap();
    assert_eq!(s.doc().unwrap().doc.assets[&aid].page, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pdf_reload_rejects_missing_page_without_edit() {
    let full = pdf(&[(10, 10), (20, 30)]);
    let short = pdf(&[(10, 10)]);
    let dir = std::env::temp_dir().join(format!("dc-links-pdf-page-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("new")).unwrap();
    let original = dir.join("book.pdf");
    let replacement = dir.join("new/book.pdf");
    std::fs::write(&replacement, short.clone()).unwrap();
    for command in ["links.relink", "links.relinkFolder", "links.update"] {
        std::fs::write(&original, &full).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.place", &json!({"path": original.to_string_lossy(), "pdfPage": 2})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let aid = s.doc().unwrap().doc.assets.keys().next().copied().unwrap();
        if command == "links.update" {
            std::fs::write(&original, &short).unwrap();
        }
        let st = s.doc().unwrap();
        let before = st.doc.clone();
        let revision = st.revision;
        let undo = st.history.undo.len();
        let journal = s.journal.len();
        let params = match command {
            "links.relinkFolder" => json!({"dir": dir.join("new").to_string_lossy(), "missingOnly": false}),
            "links.update" => json!({"asset": aid.0}),
            _ => json!({"asset": aid.0, "path": replacement.to_string_lossy()}),
        };
        if command == "links.relinkFolder" {
            // A folder relink skips the file it can't load and reports it.
            let r = s.execute(command, &params).unwrap();
            assert_eq!(r["relinked"], 0, "{r}");
            assert!(r["failed"][0]["error"].as_str().is_some_and(|e| e.contains("PDF page 2")), "{r}");
        } else {
            let err = s.execute(command, &params).unwrap_err();
            assert!(err.to_string().contains("PDF page 2"), "{command}: {err}");
            assert_eq!(s.journal.len(), journal);
        }
        let st = s.doc().unwrap();
        assert!(Arc::ptr_eq(&st.doc, &before), "{command}");
        assert_eq!(st.revision, revision);
        assert_eq!(st.history.undo.len(), undo);
        assert!(designcraft_render::render_pdf_page(&st.doc.assets[&aid].data.load().unwrap(), 1, 64).is_some());
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn link_status_relink_update_embed() {
    let dir = std::env::temp_dir().join(format!("dc-links-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, png(10, 10)).unwrap();
    std::fs::write(&b, png(20, 10)).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.place", &json!({"path": a.to_string_lossy(), "x": 72, "y": 72, "width": 72})).unwrap();
    crate::cmd::native_links::wait(&mut s);
    let l = s.execute("links.list", &json!({})).unwrap();
    assert_eq!(l[0]["status"], "ok");
    assert_eq!(l[0]["uses"][0]["ppi"], 10.0, "10 px over 1 inch");
    let aid = l[0]["asset"].as_u64().unwrap();
    // The file changes on disk.
    std::fs::write(&a, png(30, 10)).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "modified");
    s.execute("links.update", &json!({})).unwrap();
    let l = s.execute("links.list", &json!({})).unwrap();
    assert_eq!(l[0]["status"], "ok");
    assert_eq!(l[0]["pixels"], json!([30, 10]));
    // Missing, then relinked.
    std::fs::remove_file(&a).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "missing");
    s.execute("links.relink", &json!({"asset": aid, "path": b.to_string_lossy()})).unwrap();
    let l = s.execute("links.list", &json!({})).unwrap();
    assert_eq!((l[0]["status"].as_str(), l[0]["name"].as_str()), (Some("ok"), Some("b.png")));
    // Go to selects the frame; embed forgets the file.
    let r = s.execute("links.goTo", &json!({"asset": aid})).unwrap();
    assert_eq!(r["ids"].as_array().unwrap().len(), 1);
    s.execute("links.embed", &json!({"asset": aid})).unwrap();
    assert_eq!(s.execute("links.list", &json!({})).unwrap()[0]["status"], "embedded");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A temporary folder, removed when dropped.
#[cfg(not(target_arch = "wasm32"))]
struct TempDir(std::path::PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dc-links-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Two valid PNGs of one byte length with other pixels (a uniform fill compresses to the same size).
fn same_size_pngs() -> (Vec<u8>, Vec<u8>) {
    let a = designcraft_render::Rendered { width: 30, height: 20, pixels: vec![200u8; 30 * 20 * 4] }.to_png();
    let b = designcraft_render::Rendered { width: 30, height: 20, pixels: vec![100u8; 30 * 20 * 4] }.to_png();
    assert_eq!(a.len(), b.len());
    (a, b)
}

/// Place a file and let the background job link it ([`crate::cmd::native_links::prepare`]).
fn placed(s: &mut Session, params: Value) -> AssetId {
    let id = AssetId(s.execute("file.place", &params).unwrap()["asset"].as_u64().unwrap());
    crate::cmd::native_links::wait(s);
    id
}

fn asset_of(s: &Session, id: AssetId) -> Arc<designcraft_doc::Asset> {
    Arc::clone(&s.doc().unwrap().doc.assets[&id])
}

fn row(s: &mut Session, id: AssetId) -> Value {
    s.execute("links.list", &json!({})).unwrap().as_array().unwrap().iter().find(|r| r["asset"] == id.0).unwrap().clone()
}

/// The format version a saved bundle declares.
#[cfg(not(target_arch = "wasm32"))]
fn bundle_version(bytes: &[u8]) -> (u64, Vec<String>) {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    let mut version = 0;
    for name in names.iter().filter(|n| n.ends_with(".json")) {
        let mut text = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut text).unwrap();
        if let Ok(v) = serde_json::from_str::<Value>(&text)
            && v.get("format").is_some()
        {
            version = v["version"].as_u64().unwrap();
        }
    }
    (version, names.into_iter().filter(|n| n.starts_with("assets/")).collect())
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_file_placed_from_a_path_links_to_it_and_embed_true_embeds_it() {
    use designcraft_doc::Storage;
    let dir = TempDir::new("place");
    let path = dir.0.join("art.png");
    let bytes = crate::tests::past_auto_embed(&same_size_pngs().0);
    std::fs::write(&path, &bytes).unwrap();
    set_age(&path, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();

    let id = placed(&mut s, json!({"path": path.to_string_lossy()}));
    let a = asset_of(&s, id);
    assert_eq!(a.storage, Storage::Linked);
    assert!(a.data.is_linked() && a.data.embedded_bytes().is_none(), "no embedded copy");
    assert_eq!(a.link.as_deref(), path.to_str());
    assert_eq!(a.link_hash.as_deref(), Some(crate::asset_io::content_hash(&bytes).as_str()));
    assert!(a.proxy.as_ref().is_some_and(|p| p.pixels == (30, 20)));
    assert_eq!(a.data.resident().as_deref(), Some(&bytes), "the bytes read for placing are kept for the first draw");
    let r = row(&mut s, id);
    assert_eq!((r["storage"].as_str(), r["status"].as_str()), (Some("linked"), Some("ok")));
    let (version, stored) = bundle_version(&designcraft_format::save(&s.doc().unwrap().doc).unwrap());
    assert_eq!((version, stored), (5, vec![]), "linked: format 5 and no copy of the file");

    let e = placed(&mut s, json!({"path": path.to_string_lossy(), "embed": true, "x": 200}));
    let a = asset_of(&s, e);
    assert_eq!(a.storage, Storage::Embedded);
    assert_eq!(a.data.embedded_bytes().map(|b| b.as_slice()), Some(bytes.as_slice()));
    assert!(a.link.is_some() && a.link_hash.is_some(), "the link record stays for Unembed");
    let r = row(&mut s, e);
    assert_eq!((r["storage"].as_str(), r["status"].as_str()), (Some("embedded"), Some("embedded")));
}

/// Placing a large image links it at once and returns before its proxy and hash are made. A save
/// in between writes the link without a hash, with a proxy made for it then; the copy reopens as
/// that link, and its open hashes the file. The background job adds the hash and proxy to the
/// live document under the key its bytes were drawn with.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn placing_leaves_the_proxy_and_hash_to_the_background() {
    use designcraft_doc::Storage;
    let dir = TempDir::new("deferred");
    let path = dir.0.join("big.png");
    let bytes = crate::tests::past_auto_embed(&png(1600, 1200));
    std::fs::write(&path, &bytes).unwrap();
    set_age(&path, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = AssetId(s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap()["asset"].as_u64().unwrap());
    let a = asset_of(&s, id);
    assert!(a.proxy.is_none() && a.link_hash.is_none(), "no proxy or hash is made while placing");
    assert_eq!((a.storage, a.link.as_deref()), (Storage::Linked, path.to_str()));
    assert_eq!(a.data.resident().as_deref(), Some(&bytes), "the bytes read for placing are kept for drawing");
    assert!(s.doc().unwrap().links.checking(), "the background job is running");
    let key = a.data.key();

    let early = dir.0.join("early.designcraft");
    s.execute("file.saveACopy", &json!({"path": early.to_string_lossy()})).unwrap();
    let mut t = Session::new();
    t.execute("file.open", &json!({"path": early.to_string_lossy()})).unwrap();
    crate::cmd::native_links::wait(&mut t);
    let c = t.doc().unwrap().doc.assets.values().next().cloned().unwrap();
    assert_eq!(c.storage, Storage::Linked);
    assert!(c.proxy.is_some(), "the save made the proxy");
    assert_eq!(c.data.load().unwrap().as_slice(), bytes.as_slice());
    let hash = crate::asset_io::content_hash(&bytes);
    assert_eq!(c.link_hash.as_deref(), Some(hash.as_str()), "the open hashed the file that matched by size and time");

    crate::cmd::native_links::wait(&mut s);
    let a = asset_of(&s, id);
    assert_eq!((a.storage, a.link_hash.as_deref()), (Storage::Linked, Some(hash.as_str())));
    assert_eq!(a.data.key(), key, "still under the key its decodes are cached by");
    assert!(a.proxy.as_ref().is_some_and(|p| p.pixels == (1024, 768)), "the proxy is made in the background");
    assert!(!s.doc().unwrap().links.checking());
}

/// A link whose modification time cannot identify its bytes must still reopen from
/// the original after an immediate save, rather than appear modified and show a proxy.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn immediate_save_preserves_a_link_without_a_trustworthy_timestamp() {
    let dir = TempDir::new("save-unverified");
    let path = dir.0.join("art.png");
    let (placed_bytes, later_bytes) = same_size_pngs();
    let (placed_bytes, later_bytes) = (crate::tests::past_auto_embed(&placed_bytes), crate::tests::past_auto_embed(&later_bytes));
    let write_art = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        // A timestamp of zero never vouches for bytes, even on a slow test runner.
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    };
    write_art(&placed_bytes);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = AssetId(s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap()["asset"].as_u64().unwrap());
    let doc = dir.0.join("doc.designcraft");
    s.execute("file.save", &json!({"path": doc.to_string_lossy()})).unwrap();

    let reopen = |path: &Path| {
        let mut t = Session::new();
        t.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
        crate::cmd::native_links::wait(&mut t);
        t
    };
    let mut t = reopen(&doc);
    assert_eq!(row(&mut t, id)["status"], "ok", "unchanged artwork must not look modified");
    let a = asset_of(&t, id);
    assert!(a.data.is_linked(), "the original must not be embedded just to save it");
    assert_eq!(a.data.load().unwrap().as_slice(), placed_bytes.as_slice());

    // Saving a copy after the disk file changes must not adopt its replacement as the original.
    write_art(&later_bytes);
    let copy = dir.0.join("copy.designcraft");
    s.execute("file.saveACopy", &json!({"path": copy.to_string_lossy()})).unwrap();
    assert_eq!(row(&mut reopen(&copy), id)["status"], "modified", "same size and timestamp do not prove identity");
    write_art(&placed_bytes);
    assert_eq!(row(&mut reopen(&copy), id)["status"], "ok", "the copy must still refer to the placed bytes");
}

/// Cmd-S right after placing a large photo writes a link and a proxy, not the photo.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_save_right_after_placing_writes_no_copy_of_the_file() {
    let dir = TempDir::new("save-at-once");
    let path = dir.0.join("photo.png");
    // Opaque noise doesn't compress: the PNG is about as large as its pixels.
    let mut seed = 0x2545_f491_u32;
    let pixels = (0..800 * 600 * 4)
        .map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            if i % 4 == 3 { 255 } else { (seed >> 24) as u8 }
        })
        .collect();
    let bytes = designcraft_render::Rendered { width: 800, height: 600, pixels }.to_png();
    std::fs::write(&path, &bytes).unwrap();
    set_age(&path, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap();
    let doc = dir.0.join("doc.designcraft");
    s.execute("file.save", &json!({"path": doc.to_string_lossy()})).unwrap();
    let saved = std::fs::metadata(&doc).unwrap().len();
    assert!(saved < bytes.len() as u64, "saved {saved} bytes for a {} byte photo", bytes.len());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_modified_link_is_updated_undoably() {
    let dir = TempDir::new("update");
    let path = dir.0.join("art.png");
    let (first, second) = same_size_pngs();
    let (first, second) = (crate::tests::past_auto_embed(&first), crate::tests::past_auto_embed(&second));
    std::fs::write(&path, &first).unwrap();
    set_age(&path, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = placed(&mut s, json!({"path": path.to_string_lossy()}));
    let key = asset_of(&s, id).data.key();

    std::fs::write(&path, &second).unwrap();
    set_age(&path, 30);
    assert_eq!(row(&mut s, id)["status"], "modified");
    assert_eq!(asset_of(&s, id).data.load().unwrap().as_slice(), first, "changed bytes are never adopted");
    assert_eq!(s.execute("links.update", &json!({"asset": id.0})).unwrap()["updated"], 1);
    let a = asset_of(&s, id);
    assert_eq!(row(&mut s, id)["status"], "ok");
    assert_ne!(a.data.key(), key);
    assert_eq!(a.link_hash.as_deref(), Some(crate::asset_io::content_hash(&second).as_str()));
    assert_eq!(a.data.load().unwrap().as_slice(), second);

    s.execute("edit.undo", &json!({})).unwrap();
    let a = asset_of(&s, id);
    assert_eq!((a.data.key(), a.link_hash.clone()), (key, Some(crate::asset_io::content_hash(&first))));
    assert_eq!(row(&mut s, id)["status"], "modified");
}

/// A linked text file's use carries its page's number too, so the Links panel can order text and graphics by page.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_linked_text_use_carries_its_page_index() {
    let dir = TempDir::new("text-page-index");
    let path = dir.0.join("note.txt");
    std::fs::write(&path, "One").unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true, "rect": [72, 72, 300, 200]})).unwrap();
    let rows = s.execute("links.list", &json!({})).unwrap();
    let text = rows.as_array().unwrap().iter().find(|r| r["story"].is_u64()).unwrap();
    assert_eq!(text["uses"][0]["pageIndex"], 0);
}

/// A linked text frame anchored into another story keeps its use's page: the one its host frame is on.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_anchored_linked_text_frame_lists_its_hosts_page() {
    let dir = TempDir::new("text-anchored-page");
    let path = dir.0.join("note.txt");
    std::fs::write(&path, "One").unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    // Placed first: with an insertion point in a story the file would go there instead.
    s.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true, "rect": [72, 72, 200, 200]})).unwrap();
    let host = s
        .execute("frame.create", &json!({"spread": 1, "rect": [72, 72, 400, 400], "content": "text", "text": "Before after and more words."}))
        .unwrap();
    let host_id = ItemId(host["id"].as_u64().unwrap());
    let sid = s.doc().unwrap().doc.item(host_id).unwrap().text_frame().unwrap().story;
    let linked = s.doc().unwrap().doc.stories.values().find(|st| st.file_link.is_some()).unwrap().frames[0].0;
    s.execute("anchored.insert", &json!({"ids": [linked], "story": sid.0, "pos": 7})).unwrap();
    let rows = s.execute("links.list", &json!({})).unwrap();
    let text = rows.as_array().unwrap().iter().find(|r| r["story"].is_u64() && r["path"].as_str().is_some_and(|p| p.ends_with("note.txt"))).unwrap();
    let host_page = s.doc().unwrap().doc.page_of_item(host_id).unwrap();
    assert_eq!(text["uses"][0]["id"], linked);
    assert_eq!(text["uses"][0]["pageIndex"], host_page);
}

/// A linked text frame anchored in a frame that is itself anchored lists the page of the outer
/// host, the one on a spread.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_linked_text_frame_anchored_through_two_hosts_lists_the_outer_hosts_page() {
    let dir = TempDir::new("text-anchored-nested-page");
    let path = dir.0.join("note.txt");
    std::fs::write(&path, "One").unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true, "rect": [72, 72, 200, 200]})).unwrap();
    let story_of = |s: &Session, id: ItemId| s.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().story;
    let frame = |s: &mut Session, spread: u64, rect: [f64; 4]| {
        let r =
            s.execute("frame.create", &json!({"spread": spread, "rect": rect, "content": "text", "text": "Before after and more words."})).unwrap();
        ItemId(r["id"].as_u64().unwrap())
    };
    let inner = frame(&mut s, 0, [0.0, 0.0, 300.0, 300.0]);
    let outer = frame(&mut s, 1, [0.0, 0.0, 500.0, 700.0]);
    let linked = s.doc().unwrap().doc.stories.values().find(|st| st.file_link.is_some()).unwrap().frames[0].0;
    let inner_story = story_of(&s, inner);
    let outer_story = story_of(&s, outer);
    s.execute("anchored.insert", &json!({"ids": [linked], "story": inner_story.0, "pos": 7})).unwrap();
    s.execute("anchored.insert", &json!({"ids": [inner.0], "story": outer_story.0, "pos": 7})).unwrap();
    let rows = s.execute("links.list", &json!({})).unwrap();
    let text = rows.as_array().unwrap().iter().find(|r| r["story"].is_u64() && r["path"].as_str().is_some_and(|p| p.ends_with("note.txt"))).unwrap();
    let outer_page = s.doc().unwrap().doc.page_of_item(outer).unwrap();
    assert_eq!(text["uses"][0]["id"], linked);
    assert_eq!(text["uses"][0]["pageIndex"], outer_page);
}

/// Update with no target reloads every modified link and leaves the others, in one undo step.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn updating_all_links_is_one_undo_step() {
    let dir = TempDir::new("update-all");
    let png = |v: u8| designcraft_render::Rendered { width: 30, height: 20, pixels: vec![v; 30 * 20 * 4] }.to_png();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let mut ids = Vec::new();
    // Different bytes each, as equal files would share one asset.
    for (i, name) in ["a.png", "b.png", "c.png"].into_iter().enumerate() {
        let path = dir.0.join(name);
        std::fs::write(&path, png(200 + i as u8)).unwrap();
        set_age(&path, 60);
        // Each file goes into a frame of its own, not into the one the last placement selected.
        s.doc_mut().unwrap().selection = Default::default();
        ids.push(placed(&mut s, json!({"path": path.to_string_lossy()})));
    }
    // Two files change; the third doesn't.
    for (i, name) in ["a.png", "b.png"].into_iter().enumerate() {
        let path = dir.0.join(name);
        std::fs::write(&path, png(100 + i as u8)).unwrap();
        set_age(&path, 30);
    }
    assert_eq!(row(&mut s, ids[0])["uses"][0]["pageIndex"], 0, "a use carries its page's number, for ordering by page");
    let keys: Vec<_> = ids.iter().map(|id| asset_of(&s, *id).data.key()).collect();
    let steps = s.doc().unwrap().history.undo.len();
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 2);
    assert_eq!(s.doc().unwrap().history.undo.len(), steps + 1);
    let now: Vec<_> = ids.iter().map(|id| asset_of(&s, *id).data.key()).collect();
    assert_ne!(now[0], keys[0]);
    assert_ne!(now[1], keys[1]);
    assert_eq!(now[2], keys[2], "an unchanged link is left alone");
    assert!(ids.iter().all(|id| row(&mut s, *id)["status"] == "ok"));

    s.execute("edit.undo", &json!({})).unwrap();
    let back: Vec<_> = ids.iter().map(|id| asset_of(&s, *id).data.key()).collect();
    assert_eq!(back, keys, "one undo restores both");
    assert_eq!(row(&mut s, ids[0])["status"], "modified");
    assert_eq!(row(&mut s, ids[1])["status"], "modified");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn embed_refuses_a_missing_link_and_unembed_links_to_the_original_or_into_a_folder() {
    use designcraft_doc::Storage;
    let dir = TempDir::new("embed");
    let path = dir.0.join("art.png");
    let (first, second) = same_size_pngs();
    let (first, second) = (crate::tests::past_auto_embed(&first), crate::tests::past_auto_embed(&second));
    std::fs::write(&path, &first).unwrap();
    set_age(&path, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = placed(&mut s, json!({"path": path.to_string_lossy()}));

    std::fs::remove_file(&path).unwrap();
    let before = s.doc().unwrap().doc.clone();
    let err = s.execute("links.embed", &json!({"asset": id.0})).unwrap_err().to_string();
    assert!(err.contains("missing"), "{err}");
    assert!(Arc::ptr_eq(&s.doc().unwrap().doc, &before));

    std::fs::write(&path, &first).unwrap();
    s.execute("links.embed", &json!({"asset": id.0})).unwrap();
    let a = asset_of(&s, id);
    assert_eq!((a.storage, a.data.embedded_bytes().map(|b| b.to_vec())), (Storage::Embedded, Some(first.clone())));
    assert_eq!(row(&mut s, id)["status"], "embedded");

    // The original still holds the bytes: linked to it again.
    let r = s.execute("links.unembed", &json!({"asset": id.0})).unwrap();
    assert_eq!(r["path"].as_str(), path.to_str());
    assert_eq!(asset_of(&s, id).storage, Storage::Linked);
    assert_eq!(row(&mut s, id)["status"], "ok");

    // Changed since: no original, so the bytes are written into `dir` (and found there next time).
    s.execute("links.embed", &json!({"asset": id.0})).unwrap();
    std::fs::write(&path, &second).unwrap();
    assert!(s.execute("links.unembed", &json!({"asset": id.0})).is_err(), "no original and no folder");
    let out = dir.0.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let r = s.execute("links.unembed", &json!({"asset": id.0, "dir": out.to_string_lossy()})).unwrap();
    let written = out.join("art.png");
    assert_eq!(r["path"].as_str(), written.to_str());
    assert_eq!(std::fs::read(&written).unwrap(), first);
    let r = row(&mut s, id);
    assert_eq!((r["storage"].as_str(), r["status"].as_str()), (Some("linked"), Some("ok")));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(asset_of(&s, id).storage, Storage::Embedded);
    s.execute("links.unembed", &json!({"asset": id.0, "dir": out.to_string_lossy()})).unwrap();
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1, "the file with the same bytes is reused");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn every_image_the_place_cursor_loads_is_linked() {
    let dir = TempDir::new("cursor");
    let files: Vec<_> = (0..3u32)
        .map(|i| {
            let path = dir.0.join(format!("{i}.png"));
            std::fs::write(&path, crate::tests::past_auto_embed(&png(10 + i, 10))).unwrap();
            json!({"path": path.to_string_lossy()})
        })
        .collect();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("place.load", &json!({"files": files})).unwrap();
    crate::cmd::native_links::wait(&mut s);
    s.execute("place.contactSheet", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    let used = d.used_assets();
    assert_eq!(used.len(), 3);
    assert!(used.iter().all(|id| d.assets[id].storage == designcraft_doc::Storage::Linked && d.assets[id].data.is_linked()));
}

/// Update right after a document opens, before its background check of the linked files is in:
/// a file found changed is read again, not skipped as still being checked (#4104).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn update_right_after_opening_reads_a_changed_file() {
    let dir = TempDir::new("update-while-checking");
    let path = dir.0.join("art.png");
    let (placed_bytes, later_bytes) = (crate::tests::past_auto_embed(&png(10, 10)), crate::tests::past_auto_embed(&png(20, 10)));
    std::fs::write(&path, &placed_bytes).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = placed(&mut s, json!({"path": path.to_string_lossy()}));
    let doc = dir.0.join("doc.designcraft");
    s.execute("file.save", &json!({"path": doc.to_string_lossy()})).unwrap();
    std::fs::write(&path, &later_bytes).unwrap();

    let mut t = Session::new();
    t.execute("file.open", &json!({"path": doc.to_string_lossy()})).unwrap();
    assert!(t.doc().unwrap().links.checking(), "the open's check of the linked file is not in yet");
    let r = t.execute("links.update", &json!({"asset": id.0})).unwrap();
    assert_eq!(r["updated"], 1, "{r}");
    let a = asset_of(&t, id);
    assert_ne!(a.pixels, Some((10, 10)), "the graphic takes the changed file");
    assert!(a.data.load().is_ok_and(|b| *b == later_bytes));
}

/// The relink-one-placement tests as written for the placement-relink change, kept next to the
/// same-named tests of the default branch above.
mod placement_relink {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn relink_one_placement_is_atomic_reuses_assets_and_cleans_orphans() {
        let dir = std::env::temp_dir().join(format!("dc-links-placement-relink-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        let b = dir.join("b.png");
        let c = dir.join("c.png");
        std::fs::write(&a, png(10, 10)).unwrap();
        std::fs::write(&b, png(20, 10)).unwrap();
        std::fs::write(&c, png(30, 10)).unwrap();

        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let first = s.execute("file.place", &json!({"path": a.to_string_lossy(), "x": 72, "y": 72, "width": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        s.execute("selection.set", &json!({"ids": [first["id"]]})).unwrap();
        let second = s.execute("edit.duplicate", &json!({})).unwrap();
        let first_id = ItemId(first["id"].as_u64().unwrap());
        let second_id = ItemId(second["ids"][0].as_u64().unwrap());

        let shared = s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset;
        assert_eq!(s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset, shared);
        assert_eq!(s.doc().unwrap().doc.assets.len(), 1);
        let before_second = s.doc().unwrap().doc.item(second_id).unwrap().clone();

        // A failed file read is atomic: no asset/id split and no placement change.
        let missing = dir.join("missing.png");
        assert!(s.execute("links.relink", &json!({"item": second_id.0, "path": missing.to_string_lossy()})).is_err());
        assert_eq!(s.doc().unwrap().doc.assets.len(), 1);
        assert_eq!(s.doc().unwrap().doc.item(second_id).unwrap(), &before_second);

        let relinked = s.execute("links.relink", &json!({"item": second_id.0, "path": b.to_string_lossy()})).unwrap();
        let replacement = AssetId(relinked["asset"].as_u64().unwrap());
        assert_ne!(replacement, shared);
        assert_eq!(relinked["warnings"], json!([]));
        assert_eq!(s.doc().unwrap().doc.assets.len(), 2);
        assert_eq!(s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset, shared, "the first placement keeps A");
        assert_eq!(s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset, replacement, "only the second placement changes");

        // The frame and the placement's fitting stay the same; only the asset, and the graphic's size and
        // transform under the relink size rule (tested on its own), change.
        let mut after_second = s.doc().unwrap().doc.item(second_id).unwrap().clone();
        let Content::Graphic(before_graphic) = &before_second.content else { panic!("the placed item is a graphic") };
        let Content::Graphic(after_graphic) = &mut after_second.content else { panic!("the placed item must remain a graphic") };
        after_graphic.asset = shared;
        after_graphic.size = before_graphic.size;
        after_graphic.xf = before_graphic.xf;
        assert_eq!(after_second, before_second);

        let go = s.execute("links.goTo", &json!({"item": second_id.0})).unwrap();
        assert_eq!(go["ids"], json!([second_id.0]), "placement Go To selects only that item");

        // After the first split, B has one placement, so relinking that placement to C keeps
        // the same asset id and changes only the source held by that asset.
        let c_result = s.execute("links.relink", &json!({"item": second_id.0, "path": c.to_string_lossy()})).unwrap();
        let c_asset = AssetId(c_result["asset"].as_u64().unwrap());
        assert_eq!(c_asset, replacement);
        assert_eq!(s.doc().unwrap().doc.assets.len(), 2, "A + the in-place C replacement");
        assert_eq!(s.doc().unwrap().doc.assets[&replacement].link.as_deref(), c.to_str());

        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset, replacement);
        assert_eq!(s.doc().unwrap().doc.assets[&replacement].link.as_deref(), b.to_str(), "undo restores B in the same asset id");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset, shared, "undo restores the shared source");
        assert_eq!(s.doc().unwrap().doc.assets.len(), 1, "undo removes the split asset");

        // If the target file already exists as another asset, placement relink reuses that asset id.
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let third = s.execute("file.place", &json!({"path": b.to_string_lossy(), "x": 280, "y": 72, "width": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let third_id = ItemId(third["id"].as_u64().unwrap());
        let existing_b = s.doc().unwrap().doc.item(third_id).and_then(Item::graphic).unwrap().asset;
        let reused = s.execute("links.relink", &json!({"item": second_id.0, "path": b.to_string_lossy()})).unwrap();
        assert_eq!(AssetId(reused["asset"].as_u64().unwrap()), existing_b);
        assert_eq!(s.doc().unwrap().doc.assets.len(), 2, "A and the reused B asset");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn relink_single_placement_keeps_its_asset_id() {
        let dir = std::env::temp_dir().join(format!("dc-links-single-relink-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        let b = dir.join("b.png");
        std::fs::write(&a, png(10, 10)).unwrap();
        std::fs::write(&b, png(20, 10)).unwrap();

        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let placed = s.execute("file.place", &json!({"path": a.to_string_lossy()})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let item = ItemId(placed["id"].as_u64().unwrap());
        let aid = s.doc().unwrap().doc.item(item).and_then(Item::graphic).unwrap().asset;
        let r = s.execute("links.relink", &json!({"item": item.0, "path": b.to_string_lossy()})).unwrap();
        assert_eq!(AssetId(r["asset"].as_u64().unwrap()), aid);
        assert_eq!(s.doc().unwrap().doc.assets.len(), 1);
        assert_eq!(s.doc().unwrap().doc.assets[&aid].link.as_deref(), b.to_str());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn relink_single_placement_to_existing_asset_removes_orphan_source() {
        let dir = std::env::temp_dir().join(format!("dc-links-orphan-relink-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        let b = dir.join("b.png");
        std::fs::write(&a, png(10, 10)).unwrap();
        std::fs::write(&b, png(20, 10)).unwrap();

        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let first = s.execute("file.place", &json!({"path": a.to_string_lossy(), "x": 72, "y": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let second = s.execute("file.place", &json!({"path": b.to_string_lossy(), "x": 180, "y": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let first_id = ItemId(first["id"].as_u64().unwrap());
        let second_id = ItemId(second["id"].as_u64().unwrap());
        let a_asset = s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset;
        let b_asset = s.doc().unwrap().doc.item(second_id).and_then(Item::graphic).unwrap().asset;
        assert_ne!(a_asset, b_asset);
        assert_eq!(s.doc().unwrap().doc.assets.len(), 2);

        let r = s.execute("links.relink", &json!({"item": first_id.0, "path": b.to_string_lossy()})).unwrap();
        assert_eq!(AssetId(r["asset"].as_u64().unwrap()), b_asset, "existing B asset is reused");
        assert_eq!(s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset, b_asset);
        assert_eq!(s.doc().unwrap().doc.assets.len(), 1, "the now-unused A asset is removed");
        assert!(!s.doc().unwrap().doc.assets.contains_key(&a_asset));

        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(first_id).and_then(Item::graphic).unwrap().asset, a_asset);
        assert_eq!(s.doc().unwrap().doc.assets.len(), 2, "undo restores the removed source asset");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn link_commands_reject_conflicting_and_invalid_item_targets() {
        let dir = std::env::temp_dir().join(format!("dc-links-invalid-target-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.png");
        std::fs::write(&path, png(10, 10)).unwrap();

        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = ItemId(s.execute("frame.create", &json!({"rect": [72, 72, 144, 144]})).unwrap()["id"].as_u64().unwrap());
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let placed = s.execute("file.place", &json!({"path": path.to_string_lossy(), "x": 180, "y": 72})).unwrap();
        crate::cmd::native_links::wait(&mut s);
        let graphic = ItemId(placed["id"].as_u64().unwrap());
        let aid = s.doc().unwrap().doc.item(graphic).and_then(Item::graphic).unwrap().asset;

        for command in ["links.goTo", "links.relink"] {
            let mut p = json!({"asset": aid.0, "item": graphic.0});
            if command == "links.relink" {
                p["path"] = json!(path.to_string_lossy());
            }
            let e = s.execute(command, &p).unwrap_err().to_string();
            assert!(e.contains("mutually exclusive"), "{command}: {e}");
        }

        let e = s.execute("links.goTo", &json!({"item": 999_999_u64})).unwrap_err().to_string();
        assert!(e.contains("no such item"), "{e}");
        let e = s.execute("links.goTo", &json!({"item": frame.0})).unwrap_err().to_string();
        assert!(e.contains("not a placed graphic"), "{e}");
        let e = s.execute("links.relink", &json!({"item": frame.0, "path": path.to_string_lossy()})).unwrap_err().to_string();
        assert!(e.contains("not a placed graphic"), "{e}");

        let mut broken = s.doc().unwrap().doc.item(graphic).unwrap().graphic().unwrap().clone();
        broken.asset = AssetId(999_999);
        Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(graphic).unwrap().content = Content::Graphic(broken);
        let e = s.execute("links.relink", &json!({"item": graphic.0, "path": path.to_string_lossy()})).unwrap_err().to_string();
        assert!(e.contains("missing asset"), "{e}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A one-sheet `.xlsx` with `rows` inside its `<sheetData>`; cell style 1 has a solid yellow fill.
/// `extra` parts change the file's bytes without changing its cells, as saving it again does.
#[cfg(not(target_arch = "wasm32"))]
fn workbook(rows: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    use std::io::Write;
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let parts = [
        (
            "_rels/.rels",
            format!(r#"<Relationships xmlns="{PKG}"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        ),
        (
            "xl/workbook.xml",
            format!(r#"<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets><sheet name="Prices" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(
                r#"<Relationships xmlns="{PKG}"><Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{REL}/styles" Target="styles.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/styles.xml",
            format!(
                r#"<styleSheet xmlns="{MAIN}"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/></patternFill></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/><xf numFmtId="0" fontId="0" fillId="2" borderId="0" applyFill="1"/></cellXfs></styleSheet>"#
            ),
        ),
        ("xl/worksheets/sheet1.xml", format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{rows}</sheetData></worksheet>"#)),
    ];
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for (name, body) in parts.iter().map(|(n, b)| (*n, b.as_str())).chain(extra.iter().copied()) {
        w.start_file(name, o).unwrap();
        w.write_all(body.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// A spreadsheet placed into a new frame, linked, with the `sheet` options given; its story.
#[cfg(not(target_arch = "wasm32"))]
fn placed_sheet(s: &mut Session, path: &Path, sheet: Value) -> StoryId {
    let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true, "rect": [72, 72, 500, 300], "sheet": sheet})).unwrap();
    StoryId(r["story"].as_u64().unwrap())
}

/// The first table of story `sid`.
#[cfg(not(target_arch = "wasm32"))]
fn first_table(s: &Session, sid: StoryId) -> designcraft_doc::Table {
    let st = s.doc().unwrap().doc.story(sid).unwrap();
    let id = st.paras.iter().find_map(|p| p.table).unwrap();
    (*st.tables[&id]).clone()
}

/// Update Link follows the mode a spreadsheet was placed with. Formatted on First Import keeps
/// the table's formatting (here a fill edited in the layout) and takes the file's new texts and
/// row; Formatted rebuilds the table, so the edited fill goes. Both curl the new text's quotes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_link_update_follows_the_formatting_mode() {
    let dir = TempDir::new("sheet-modes");
    let a1 = |v: &str| format!(r#"<c r="A1" s="1" t="inlineStr"><is><t>{v}</t></is></c>"#);
    let first = workbook(&format!(r#"<row r="1">{}<c r="B1"><v>2</v></c></row>"#, a1("Tea")), &[]);
    let second = workbook(&format!(r#"<row r="1">{}<c r="B1"><v>2</v></c></row><row r="2"><c r="A2"><v>3</v></c></row>"#, a1("\"Coffee\"")), &[]);
    for mode in ["formattedOnce", "formatted"] {
        let path = dir.0.join(format!("{mode}.xlsx"));
        std::fs::write(&path, &first).unwrap();
        set_age(&path, 60);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let sid = placed_sheet(&mut s, &path, json!({"table": mode, "quotes": true}));
        let before = first_table(&s, sid);
        s.execute("table.setCell", &json!({"story": sid.0, "table": before.id, "rows": [0, 0], "cols": [0, 0], "fill": "[Black]"})).unwrap();
        let edited = first_table(&s, sid).cell(0, 0).unwrap().fill.clone();
        assert_ne!(edited, before.cell(0, 0).unwrap().fill, "{mode}: the fill was edited");

        std::fs::write(&path, &second).unwrap();
        set_age(&path, 30);
        assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1, "{mode}");
        let after = first_table(&s, sid);
        let cell = after.cell(0, 0).unwrap();
        assert_eq!(cell.text.text.trim_matches(|c: char| !c.is_alphanumeric()), "Coffee", "{mode}: the file's new value");
        assert!(!cell.text.text.contains('"'), "{mode}: the new value's quotes are curled: {:?}", cell.text.text);
        assert_eq!(after.nrows(), before.nrows() + 1, "{mode}: the file's new row");
        if mode == "formattedOnce" {
            assert_eq!(cell.fill, edited, "the fill edited in the layout stays");
        } else {
            assert_eq!(cell.fill, before.cell(0, 0).unwrap().fill, "a rebuild brings back the file's fill");
        }
    }
}

/// Update Link of a table placed Formatted on First Import writes into that table, not into a
/// table the user inserted before it in the story.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_link_update_refreshes_the_linked_table_not_an_earlier_one() {
    let dir = TempDir::new("sheet-linked-table");
    let path = dir.0.join("once.xlsx");
    let cell = |v: &str| format!(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>{v}</t></is></c></row>"#);
    std::fs::write(&path, workbook(&cell("Tea"), &[])).unwrap();
    set_age(&path, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let sid = placed_sheet(&mut s, &path, json!({"table": "formattedOnce"}));
    let linked = first_table(&s, sid).id;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    let added = s.execute("table.insert", &json!({"rows": 2, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    let table = |s: &Session, id: u64| (*s.doc().unwrap().doc.story(sid).unwrap().tables[&id]).clone();
    assert_eq!(first_table(&s, sid).id, added, "the inserted table comes first");
    let shape = |t: &designcraft_doc::Table| (t.nrows(), t.ncols(), t.plain_text());
    let untouched = shape(&table(&s, added));

    std::fs::write(&path, workbook(&cell("Coffee"), &[])).unwrap();
    set_age(&path, 30);
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    assert_eq!(shape(&table(&s, added)), untouched, "the inserted table keeps its shape and texts");
    assert!(table(&s, linked).plain_text().contains("Coffee"), "the linked table takes the file's new text");
}

/// A spreadsheet link saved before links kept their import options (no `sheet`) updates to the
/// table it was placed as: the hidden row and the number's full precision stay, as when it was
/// placed.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_old_link_without_a_sheet_updates_to_the_same_table() {
    let dir = TempDir::new("sheet-old-link");
    let path = dir.0.join("old.xlsx");
    let rows = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Pi</t></is></c><c r="B1"><v>3.14159265</v></c></row><row r="2" hidden="1"><c r="A2" t="inlineStr"><is><t>Hidden</t></is></c></row><row r="3"><c r="C3"><v>1</v></c></row>"#;
    std::fs::write(&path, workbook(rows, &[])).unwrap();
    set_age(&path, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let sid = placed_sheet(&mut s, &path, Value::Null);
    // The link as an older DesignCraft saved it.
    let st = s.doc_mut().unwrap();
    Arc::make_mut(&mut st.doc).story_mut(sid).unwrap().file_link.as_mut().unwrap().sheet = None;
    let shape = |t: &designcraft_doc::Table| (t.nrows(), t.ncols(), t.plain_text());
    let before = shape(&first_table(&s, sid));
    assert!(before.2.contains("Hidden") && before.2.contains("3.14159265"), "placed as before: {before:?}");

    // Saved again with the same cells: other bytes, so the link reads as modified.
    std::fs::write(&path, workbook(rows, &[("docProps/app.xml", "<Properties/>")])).unwrap();
    set_age(&path, 30);
    assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
    assert_eq!(shape(&first_table(&s, sid)), before);
}

/// A spreadsheet placed as an unformatted table with no table style named takes the cell style
/// [Basic Table] gives it, on placing and again on Update Link; so does one whose named table
/// style is gone by the update.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_unformatted_spreadsheet_takes_the_basic_table_cell_style() {
    let dir = TempDir::new("sheet-basic-table");
    let row = |v: &str| workbook(&format!(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>{v}</t></is></c></row>"#), &[]);
    let look = |s: &Session, sid: StoryId| {
        let t = first_table(s, sid);
        let c = t.cell(0, 0).unwrap();
        (c.text.text.clone(), c.style.clone(), c.fill.clone(), c.insets)
    };
    let body = |text: &str| (text.to_string(), "Body".to_string(), "[Black]".to_string(), [8.0; 4]);
    for named in [false, true] {
        let path = dir.0.join(format!("named-{named}.xlsx"));
        std::fs::write(&path, row("Tea")).unwrap();
        set_age(&path, 60);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "insets": 8})).unwrap();
        s.execute("style.table.edit", &json!({"name": "[Basic Table]", "body": "Body"})).unwrap();
        s.execute("style.table.create", &json!({"name": "Grid"})).unwrap();
        let options = if named { json!({"table": "unformatted", "tableStyle": "Grid"}) } else { Value::Null };
        let sid = placed_sheet(&mut s, &path, options);
        if named {
            s.execute("style.table.delete", &json!({"name": "Grid"})).unwrap();
        } else {
            assert_eq!(look(&s, sid), body("Tea"));
        }

        std::fs::write(&path, row("Coffee")).unwrap();
        set_age(&path, 30);
        assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1);
        assert_eq!(look(&s, sid), body("Coffee"), "named: {named}");
    }
}

/// A spreadsheet placed into text on a path comes in as text, and Update Link keeps it text.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_link_update_on_a_path_keeps_the_spreadsheet_as_text() {
    let dir = TempDir::new("sheet-path");
    let row = |v: &str| workbook(&format!(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>{v}</t></is></c><c r="B1"><v>2</v></c></row>"#), &[]);
    let path = dir.0.join("on-path.xlsx");
    std::fs::write(&path, row("Tea")).unwrap();
    set_age(&path, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let line = s.execute("line.create", &json!({"a": [100, 600], "b": [400, 600]})).unwrap()["id"].as_u64().unwrap();
    s.execute("type.onPath", &json!({"id": line, "text": ""})).unwrap();
    // The path itself holds the text; placed into it with nothing selected, the story is linked.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let frame = line;
    let placed =
        s.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true, "frame": frame, "sheet": {"table": "formatted"}})).unwrap();
    let sid = StoryId(placed["story"].as_u64().unwrap());
    let has_table =
        |s: &Session| s.doc().unwrap().doc.story(sid).is_some_and(|st| !st.tables.is_empty() || st.text.contains(designcraft_doc::TABLE_ANCHOR));
    assert!(s.doc().unwrap().doc.story(sid).unwrap().file_link.is_some(), "linked: {placed}");
    assert!(!has_table(&s), "placed as text");

    std::fs::write(&path, row("Coffee")).unwrap();
    set_age(&path, 10);
    let updated = s.execute("links.update", &json!({})).unwrap();
    assert_eq!(updated["updated"], 1, "{updated}");
    assert!(!has_table(&s), "still text after the update");
    assert!(s.doc().unwrap().doc.story(sid).unwrap().text.contains("Coffee"));
}

/// The size rule: a placement relinked to a file of another shape fits the old graphic's box
/// (inside it, touching two opposite sides, uniformly scaled) with Relink Preserves Image
/// Dimensions on; with it off it keeps its scale; an auto-fit frame fits the new file either way.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn relink_sizes_the_new_file_by_the_preference_or_the_frame_fitting() {
    use designcraft_doc::Graphic;
    use designcraft_geom::Rect;
    let dir = TempDir::new("size-rule");
    let wide = dir.0.join("wide.png");
    std::fs::write(&wide, png(20, 10)).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    // Square graphics of files of their own, each 100 pt wide in a frame of its size.
    let place = |s: &mut Session, k: u32| {
        let path = dir.0.join(format!("square{k}.png"));
        std::fs::write(&path, png(10 + 2 * k, 10 + 2 * k)).unwrap();
        let r = s.execute("file.place", &json!({"path": path.to_string_lossy(), "x": 36 + 150 * k, "y": 72, "width": 100})).unwrap();
        crate::cmd::native_links::wait(s);
        (ItemId(r["id"].as_u64().unwrap()), r["asset"].as_u64().unwrap())
    };
    let (on, off, fit) = (place(&mut s, 0), place(&mut s, 1), place(&mut s, 2));
    s.execute("object.fittingOptions", &json!({"ids": [fit.0.0], "autoFit": true, "fitting": "fitProportionally"})).unwrap();
    let graphic = |s: &Session, id: ItemId| s.doc().unwrap().doc.item(id).and_then(Item::graphic).unwrap().clone();
    let bbox = |g: &Graphic| g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1));
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let uniform = |g: &Graphic| close(bbox(g).width() / g.size.0, bbox(g).height() / g.size.1);
    // Inside `outer`, touching it on two opposite sides.
    let fits = |b: Rect, outer: Rect| {
        let inside = b.x0 >= outer.x0 - 1e-6 && b.y0 >= outer.y0 - 1e-6 && b.x1 <= outer.x1 + 1e-6 && b.y1 <= outer.y1 + 1e-6;
        inside && ((close(b.x0, outer.x0) && close(b.x1, outer.x1)) || (close(b.y0, outer.y0) && close(b.y1, outer.y1)))
    };
    let path = wide.to_string_lossy();

    s.prefs.relink_preserves_dimensions = true;
    let before = graphic(&s, on.0);
    s.execute("links.relink", &json!({"asset": on.1, "path": path})).unwrap();
    let after = graphic(&s, on.0);
    assert!(after.size.0 > after.size.1, "the graphic takes the new file's shape");
    assert!(fits(bbox(&after), bbox(&before)) && uniform(&after), "on: the new file fits the old box, undistorted");

    let before = graphic(&s, off.0);
    s.execute("links.relink", &json!({"asset": off.1, "path": path, "preserveDimensions": false})).unwrap();
    let after = graphic(&s, off.0);
    assert!(close(bbox(&after).width() / after.size.0, bbox(&before).width() / before.size.0) && uniform(&after), "off: the scale stays");
    assert_ne!(bbox(&after), bbox(&before), "off: the box follows the new file's shape");

    let frame = s.doc().unwrap().doc.item(fit.0).unwrap().inner_bounds();
    s.execute("links.relink", &json!({"asset": fit.1, "path": path, "preserveDimensions": false})).unwrap();
    assert!(fits(bbox(&graphic(&s, fit.0)), frame), "an auto-fit frame fits the new file whatever the preference");
}

/// A relinked cell picture is sized as Table › Place Graphic sizes one: in a row that grows (At
/// Least) it spans the graphic content box, which the graphic insets set, and the row takes its
/// depth, however short the row's minimum.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_relinked_cell_picture_spans_the_graphic_box_of_a_row_that_grows() {
    use designcraft_geom::Rect;
    let dir = TempDir::new("cell-relink");
    let (square, tall) = (dir.0.join("square.png"), dir.0.join("tall.png"));
    std::fs::write(&square, png(10, 10)).unwrap();
    std::fs::write(&tall, png(10, 20)).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let sid = StoryId(s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap()["story"].as_u64().unwrap());
    s.execute("text.insert", &json!({"text": "Intro"})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let cell = json!({"row": 0, "col": 0, "insets": 0, "graphicInsets": 20, "rowOptions": {"mode": "atLeast", "height": 3}});
    s.execute("table.setCell", &cell).unwrap();
    let place = json!({"row": 0, "col": 0, "path": square.to_string_lossy()});
    let asset = s.execute("table.placeGraphic", &place).unwrap()["asset"].as_u64().unwrap();
    crate::cmd::native_links::wait(&mut s);
    let table = |s: &Session| s.doc().unwrap().doc.story(sid).and_then(|st| st.find_table(tid)).unwrap().clone();
    let shown = |s: &Session| {
        let g = table(s).cell(0, 0).and_then(|c| c.graphic.clone()).unwrap();
        g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1))
    };
    let content = table(&s).columns[0].width - 40.0;
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    assert!(close(shown(&s).width(), content), "placed: the picture spans the graphic content box");

    s.execute("links.relink", &json!({"asset": asset, "path": tall.to_string_lossy(), "preserveDimensions": false})).unwrap();
    let after = shown(&s);
    assert!(close(after.width(), content), "relinked: the picture spans the graphic content box, {after:?} in {content}");
    assert!(after.height() > after.width(), "relinked: the picture keeps the new file's shape, the row growing to it");
}

/// A 2×2 uncompressed RGB TIFF.
#[cfg(not(target_arch = "wasm32"))]
fn rgb_tiff() -> Vec<u8> {
    let mut tiff = b"II".to_vec();
    tiff.extend(42u16.to_le_bytes());
    tiff.extend(8u32.to_le_bytes());
    tiff.extend(10u16.to_le_bytes());
    // Width, height, bits per sample (at 134), no compression, RGB, strip offset (140), samples
    // per pixel, rows per strip, strip byte count, chunky planes.
    for (tag, ty, count, value) in [
        (256u16, 4u16, 1u32, 2u32),
        (257, 4, 1, 2),
        (258, 3, 3, 134),
        (259, 3, 1, 1),
        (262, 3, 1, 2),
        (273, 4, 1, 140),
        (277, 3, 1, 3),
        (278, 4, 1, 2),
        (279, 4, 1, 12),
        (284, 3, 1, 1),
    ] {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(ty.to_le_bytes());
        tiff.extend(count.to_le_bytes());
        tiff.extend(value.to_le_bytes());
    }
    tiff.extend(0u32.to_le_bytes());
    for _ in 0..3 {
        tiff.extend(8u16.to_le_bytes());
    }
    tiff.extend([255, 0, 0].repeat(4));
    tiff
}

/// A TIFF may have layers, and nothing read from it says whether it does: a relink to one keeps
/// the placement's layer options (#3917).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn tiff_relink_keeps_the_placement_s_layer_options() {
    let dir = TempDir::new("tiff-layers");
    let (a, t) = (dir.0.join("a.png"), dir.0.join("layered.tif"));
    std::fs::write(&a, png(10, 10)).unwrap();
    std::fs::write(&t, rgb_tiff()).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("file.place", &json!({"path": a.to_string_lossy()})).unwrap();
    crate::cmd::native_links::wait(&mut s);
    let (id, aid) = (ItemId(r["id"].as_u64().unwrap()), r["asset"].as_u64().unwrap());
    let mut g = s.doc().unwrap().doc.item(id).and_then(Item::graphic).unwrap().clone();
    g.layer_options = Some(Box::default());
    Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id).unwrap().content = Content::Graphic(g);

    s.execute("links.relink", &json!({"asset": aid, "path": t.to_string_lossy()})).unwrap();
    let g = s.doc().unwrap().doc.item(id).and_then(Item::graphic).unwrap().clone();
    assert_eq!(s.doc().unwrap().doc.assets[&g.asset].mime, "image/tiff", "the graphic shows the TIFF");
    assert!(g.layer_options.is_some(), "the placement keeps its layer options");
}

/// Relinking one missing graphic with `findOthers` relinks the other missing ones in the same
/// undo step: one moved with its subfolder (found by the relink's folder change), one moved from
/// another folder into the new file's folder (found by its name). A same-named file with other
/// contents is not taken: its graphic stays missing and is named in `notFound`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn relink_with_find_others_relinks_the_other_missing_graphics() {
    let dir = TempDir::new("find-others");
    let svg = |w: u32| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="10"/>"#);
    let (art, elsewhere) = (dir.0.join("art"), dir.0.join("elsewhere"));
    std::fs::create_dir_all(art.join("sub")).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let files = [art.join("a.svg"), art.join("sub/b.svg"), art.join("d.svg"), elsewhere.join("e.svg")];
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for f in &files {
        std::fs::write(f, svg(10)).unwrap();
        s.doc_mut().unwrap().selection = Default::default();
        placed(&mut s, json!({"path": f.to_string_lossy()}));
    }
    // The folder moves into a subfolder tree; e.svg lands beside a.svg; d.svg's file is replaced
    // by another graphic of the same name.
    let moved = dir.0.join("moved");
    std::fs::create_dir_all(&moved).unwrap();
    std::fs::rename(&art, moved.join("art")).unwrap();
    std::fs::rename(elsewhere.join("e.svg"), moved.join("art/e.svg")).unwrap();
    std::fs::write(moved.join("art/d.svg"), svg(20)).unwrap();

    let by_name = |s: &Session, name: &str| s.doc().unwrap().doc.assets.values().find(|a| a.name == name).unwrap().clone();
    let missing = |s: &Session, name: &str| {
        let document = s.doc().unwrap().path.as_deref().map(Path::new);
        image_status(&by_name(s, name), document, &mut ImageChecks::new(), None).0 == "missing"
    };
    let names = ["a.svg", "b.svg", "d.svg", "e.svg"];
    assert!(names.iter().all(|n| missing(&s, n)), "every graphic is missing after the move");
    assert!(by_name(&s, "d.svg").link_hash.is_some(), "the test needs d.svg's recorded hash");
    let a = by_name(&s, "a.svg").id;

    let undo = s.doc().unwrap().history.undo.len();
    let path = moved.join("art/a.svg");
    let r = s.execute("links.relink", &json!({"asset": a.0, "path": path.to_string_lossy(), "findOthers": true})).unwrap();
    assert!(!missing(&s, "a.svg") && !missing(&s, "b.svg") && !missing(&s, "e.svg"), "{r}");
    assert!(missing(&s, "d.svg"), "a file with other contents is not taken");
    assert_eq!(r["others"]["relinked"], 2, "{r}");
    assert_eq!(r["others"]["notFound"], json!(["d.svg"]), "{r}");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1, "one undo step");

    s.execute("edit.undo", &json!({})).unwrap();
    assert!(names.iter().all(|n| missing(&s, n)), "one undo makes them all missing again");
}

/// A small bitmap placed from disk is kept in the document and still follows its file: listed
/// `ok`, then `modified` when the file changes, and Update reads the new bytes in. A file over the
/// limit links as before.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_small_bitmap_placed_from_disk_is_kept_in_the_document_and_follows_its_file() {
    use designcraft_doc::Storage;
    let dir = TempDir::new("auto-embed");
    let (first, _) = same_size_pngs();
    let small = dir.0.join("small.png");
    std::fs::write(&small, &first).unwrap();
    set_age(&small, 60);
    let big = dir.0.join("big.png");
    std::fs::write(&big, crate::tests::past_auto_embed(&first)).unwrap();
    set_age(&big, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();

    let id = placed(&mut s, json!({"path": small.to_string_lossy()}));
    let a = asset_of(&s, id);
    assert_eq!(a.storage, Storage::Embedded);
    assert_eq!(a.link.as_deref(), small.to_str(), "the link record stays");
    let (_, stored) = bundle_version(&designcraft_format::save(&s.doc().unwrap().doc).unwrap());
    assert!(!stored.is_empty(), "a save writes the bytes into the document");
    let r = row(&mut s, id);
    assert_eq!((r["storage"].as_str(), r["autoEmbedded"].as_bool(), r["status"].as_str()), (Some("embedded"), Some(true), Some("ok")));

    let changed = png(12, 12);
    std::fs::write(&small, &changed).unwrap();
    set_age(&small, 30);
    assert_eq!(row(&mut s, id)["status"], "modified");
    assert_eq!(s.execute("links.update", &json!({"asset": id.0})).unwrap()["updated"], 1);
    let a = asset_of(&s, id);
    assert_eq!(a.data.embedded_bytes().map(|b| b.as_slice()), Some(changed.as_slice()), "Update reads the file again");
    assert!(a.auto_embedded, "still small: still kept in the document");
    assert_eq!(row(&mut s, id)["status"], "ok");

    let b = placed(&mut s, json!({"path": big.to_string_lossy(), "x": 200}));
    assert_eq!(asset_of(&s, b).storage, Storage::Linked);
    assert!(row(&mut s, b)["autoEmbedded"].is_null());
}

/// Unlink makes a linked graphic the document's own: one whose file is there keeps its bytes and
/// draws once the file is gone; one whose file is missing keeps its preview, with a warning. Undo
/// links it again.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn unlink_keeps_the_bytes_or_the_preview_of_a_missing_file() {
    use designcraft_doc::Storage;
    let dir = TempDir::new("unlink");
    let (first, _) = same_size_pngs();
    let bytes = crate::tests::past_auto_embed(&first);
    let there = dir.0.join("there.png");
    let gone = dir.0.join("gone.png");
    std::fs::write(&there, &bytes).unwrap();
    std::fs::write(&gone, crate::tests::past_auto_embed(&png(40, 10))).unwrap();
    set_age(&there, 60);
    set_age(&gone, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = placed(&mut s, json!({"path": there.to_string_lossy()}));
    let m = placed(&mut s, json!({"path": gone.to_string_lossy(), "x": 200}));
    assert_eq!(asset_of(&s, a).storage, Storage::Linked);

    let r = s.execute("links.unlink", &json!({"asset": a.0})).unwrap();
    assert!(r["warning"].is_null(), "{r}");
    std::fs::remove_file(&there).unwrap();
    let un = asset_of(&s, a);
    assert!(un.link.is_none() && un.link_hash.is_none(), "no link record left");
    assert_eq!(un.data.load().ok().as_deref(), Some(&bytes), "drawn from the document's copy with the file gone");
    assert_eq!(row(&mut s, a)["status"], "embedded");

    std::fs::remove_file(&gone).unwrap();
    let preview = asset_of(&s, m).proxy.clone().expect("a linked graphic has a preview");
    let r = s.execute("links.unlink", &json!({"asset": m.0})).unwrap();
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("missing")), "{r}");
    let un = asset_of(&s, m);
    assert_eq!((un.storage, un.pixels), (Storage::Embedded, Some(preview.pixels)));
    assert_eq!(un.data.load().ok(), preview.data.load().ok(), "the preview became the graphic's bytes");

    s.execute("edit.undo", &json!({})).unwrap();
    let back = asset_of(&s, m);
    assert_eq!((back.storage, back.link.as_deref()), (Storage::Linked, gone.to_str()));
    assert_eq!(row(&mut s, m)["status"], "missing");
}

/// `links.summary` lists a linked graphic whose file is missing and leaves out an auto-embedded
/// one, whose bytes the document has.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn links_summary_leaves_out_a_missing_auto_embedded_graphic() {
    let dir = TempDir::new("summary");
    let (first, _) = same_size_pngs();
    let linked = dir.0.join("linked.png");
    let small = dir.0.join("small.png");
    std::fs::write(&linked, crate::tests::past_auto_embed(&first)).unwrap();
    std::fs::write(&small, &first).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let l = placed(&mut s, json!({"path": linked.to_string_lossy()}));
    let a = placed(&mut s, json!({"path": small.to_string_lossy(), "x": 200}));
    std::fs::remove_file(&linked).unwrap();
    std::fs::remove_file(&small).unwrap();

    let summary = s.execute("links.summary", &json!({})).unwrap();
    let missing: Vec<u64> = summary["missing"].as_array().unwrap().iter().filter_map(|m| m["asset"].as_u64()).collect();
    assert_eq!(missing, vec![l.0]);
    assert_eq!(row(&mut s, a)["status"], "missing", "the Links panel still shows its file missing");
}

/// Whether the graphic `id` is missing, as the Links panel shows it.
#[cfg(not(target_arch = "wasm32"))]
fn is_missing_now(s: &Session, id: AssetId) -> bool {
    let document = s.doc().unwrap().path.as_deref().map(Path::new);
    image_status(&asset_of(s, id), document, &mut ImageChecks::new(), None).0 == "missing"
}

/// Find Missing Links, after a document's links moved into a subfolder of its folder: they are
/// found there and relinked in one undo step; a same-named file of the same size with other bytes
/// is not taken; a second run has nothing to relink and leaves the document untouched.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn find_missing_relinks_links_moved_near_the_document() {
    let dir = TempDir::new("find-missing");
    let svg = |w: u32| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="10"/>"#);
    assert_eq!(svg(10).len(), svg(20).len(), "the test needs two files of one size");
    let art = dir.0.join("art");
    std::fs::create_dir_all(&art).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let ids: Vec<AssetId> = ["a.svg", "b.svg", "d.svg"]
        .iter()
        .map(|name| {
            std::fs::write(art.join(name), svg(10)).unwrap();
            s.doc_mut().unwrap().selection = Default::default();
            placed(&mut s, json!({"path": art.join(name).to_string_lossy()}))
        })
        .collect();
    assert!(asset_of(&s, ids[2]).link_hash.is_some(), "the test needs d.svg's recorded hash");
    // The document's folder is `doc`; the files move into `doc/links/sub`, where d.svg is now
    // another graphic of the same size.
    let doc = dir.0.join("doc");
    let sub = doc.join("links/sub");
    std::fs::create_dir_all(&sub).unwrap();
    s.doc_mut().unwrap().path = Some(doc.join("layout.designcraft").to_string_lossy().into_owned());
    for name in ["a.svg", "b.svg"] {
        std::fs::rename(art.join(name), sub.join(name)).unwrap();
    }
    std::fs::remove_file(art.join("d.svg")).unwrap();
    std::fs::write(sub.join("d.svg"), svg(20)).unwrap();
    assert!(ids.iter().all(|id| is_missing_now(&s, *id)), "every graphic is missing after the move");

    let undo = s.doc().unwrap().history.undo.len();
    let r = s.execute("links.findMissing", &json!({})).unwrap();
    assert!(!is_missing_now(&s, ids[0]) && !is_missing_now(&s, ids[1]), "{r}");
    assert!(is_missing_now(&s, ids[2]), "a file with other bytes is not taken: {r}");
    let relinked = r["relinked"].as_array().unwrap();
    assert_eq!(relinked.len(), 2, "{r}");
    assert!(relinked.iter().all(|h| Path::new(h["path"].as_str().unwrap()).starts_with(&doc)), "{r}");
    assert_eq!(r["notFound"], json!(["d.svg"]), "{r}");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1, "one undo step");

    let before = Arc::clone(&s.doc().unwrap().doc);
    let r = s.execute("links.findMissing", &json!({})).unwrap();
    assert!(r["relinked"].as_array().unwrap().is_empty(), "{r}");
    assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing to relink: the document is untouched");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1, "and no undo step");
}

/// Hostile folders for Find Missing Links: a FIFO named like a missing graphic, symlink loops,
/// and a link whose file name holds a `\` (on Unix one name, never a file in a folder) beside a
/// file named like its last part with the same bytes. Nothing is relinked, nothing hangs.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn find_missing_takes_no_fifo_symlink_loop_or_part_of_a_backslash_name() {
    let dir = TempDir::new("find-missing-hostile");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    let (art, root) = (dir.0.join("art"), dir.0.join("root"));
    std::fs::create_dir_all(&art).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let ids: Vec<AssetId> = ["f.svg", "a\\g.svg"]
        .iter()
        .map(|name| {
            std::fs::write(art.join(name), svg).unwrap();
            s.doc_mut().unwrap().selection = Default::default();
            placed(&mut s, json!({"path": art.join(name).to_string_lossy()}))
        })
        .collect();
    std::fs::remove_dir_all(&art).unwrap();
    assert!(
        std::process::Command::new("mkfifo").arg(root.join("f.svg")).status().is_ok_and(|st| st.success()),
        "mkfifo must be available to make the FIFO this test searches past"
    );
    std::os::unix::fs::symlink(root.join("loop"), root.join("loop")).unwrap();
    std::os::unix::fs::symlink(&root, root.join("up")).unwrap();
    std::fs::write(root.join("g.svg"), svg).unwrap();
    assert!(ids.iter().all(|id| is_missing_now(&s, *id)));

    let before = Arc::clone(&s.doc().unwrap().doc);
    let r = s.execute("links.findMissing", &json!({"dirs": [root.to_string_lossy()]})).unwrap();
    assert!(r["relinked"].as_array().unwrap().is_empty(), "{r}");
    assert_eq!(r["notFound"].as_array().unwrap().len(), ids.len(), "{r}");
    assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "the document is untouched");
}

/// A small bitmap placed twice from one file, kept in the document by the size rule and embedded
/// by choice, stays two graphics: only the first follows the file. Once the file changed, Embed of
/// the first is refused (update it first), as for a linked graphic.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_auto_embedded_graphic_stays_apart_from_an_embedded_copy_and_embed_checks_its_file() {
    let dir = TempDir::new("auto-embed-apart");
    let small = dir.0.join("small.png");
    std::fs::write(&small, same_size_pngs().0).unwrap();
    set_age(&small, 60);
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let auto = placed(&mut s, json!({"path": small.to_string_lossy()}));
    s.doc_mut().unwrap().selection = Default::default();
    let chosen = placed(&mut s, json!({"path": small.to_string_lossy(), "embed": true, "x": 200}));
    assert_ne!(auto, chosen, "one follows the file, the other doesn't");
    assert!(asset_of(&s, auto).auto_embedded && !asset_of(&s, chosen).auto_embedded);

    std::fs::write(&small, png(12, 12)).unwrap();
    set_age(&small, 30);
    let e = s.execute("links.embed", &json!({"asset": auto.0})).unwrap_err().to_string();
    assert!(e.contains("changed"), "{e}");
    assert!(asset_of(&s, auto).auto_embedded, "a refused Embed leaves it following its file");
}

/// Relink to Folder: a graphic whose file moved there is relinked, and so is one nothing was read
/// from whose link names the file there (an import that didn't find it). Over every graphic
/// (`missingOnly: false`) a link that already names the file there is left alone, relative or
/// not, and of the graphics with no file there only the one the open found missing is named not
/// found, not the OK one linked elsewhere.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn relink_folder_over_every_graphic_leaves_links_there_alone_and_names_only_missing_ones() {
    let dir = TempDir::new("relink-folder-all");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    let (folder, elsewhere) = (dir.0.join("folder"), dir.0.join("elsewhere"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let place = |s: &mut Session, path: &Path| {
        std::fs::write(path, svg).unwrap();
        s.doc_mut().unwrap().selection = Default::default();
        placed(s, json!({"path": path.to_string_lossy()}))
    };
    let there = place(&mut s, &folder.join("there.svg"));
    let relative = place(&mut s, &folder.join("relative.svg"));
    let unread = place(&mut s, &folder.join("unread.svg"));
    let moved = place(&mut s, &elsewhere.join("moved.svg"));
    let ok = place(&mut s, &elsewhere.join("ok.svg"));
    place(&mut s, &elsewhere.join("gone.svg"));
    let doc = dir.0.join("doc.designcraft");
    s.execute("file.save", &json!({"path": doc.to_string_lossy()})).unwrap();
    std::fs::rename(elsewhere.join("moved.svg"), folder.join("moved.svg")).unwrap();
    std::fs::remove_file(elsewhere.join("gone.svg")).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": doc.to_string_lossy()})).unwrap();
    crate::cmd::native_links::wait(&mut s);
    s.edit(|d, _| {
        Arc::make_mut(d.assets.get_mut(&relative).unwrap()).link = Some("folder/relative.svg".into());
        let a = Arc::make_mut(d.assets.get_mut(&unread).unwrap());
        // As an IDML import leaves a graphic whose file it didn't find.
        (a.storage, a.data, a.link_hash) = (designcraft_doc::Storage::Embedded, designcraft_doc::AssetData::default(), None);
        Ok(())
    })
    .unwrap();

    let r = s.execute("links.relinkFolder", &json!({"dir": folder.to_string_lossy()})).unwrap();
    assert_eq!(r["relinked"], 2, "{r}");
    assert_eq!(r["notFound"], json!(["gone.svg"]), "{r}");
    assert_eq!(asset_of(&s, moved).link.as_deref(), folder.join("moved.svg").to_str());
    assert!(!asset_of(&s, unread).data.is_empty(), "the unread graphic is read from the file its link names");

    // Every graphic, the folder named through `..`: the links there already name their files.
    let r = s.execute("links.relinkFolder", &json!({"dir": folder.join("..").join("folder").to_string_lossy(), "missingOnly": false})).unwrap();
    assert_eq!(r["relinked"], 0, "{r}");
    assert_eq!(r["notFound"], json!(["gone.svg"]), "{r}");
    assert_eq!(asset_of(&s, relative).link.as_deref(), Some("folder/relative.svg"), "left alone");
    assert_eq!(asset_of(&s, there).link.as_deref(), folder.join("there.svg").to_str());
    assert_eq!(asset_of(&s, ok).link.as_deref(), elsewhere.join("ok.svg").to_str());
}

/// One placement of a linked graphic relinked to a file another linked graphic shows takes that
/// graphic: the file is listed once.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn relink_one_placement_to_a_linked_file_already_placed_takes_its_graphic() {
    let dir = TempDir::new("placement-linked-reuse");
    let (a, b) = (dir.0.join("a.png"), dir.0.join("b.png"));
    std::fs::write(&a, crate::tests::past_auto_embed(&png(10, 10))).unwrap();
    std::fs::write(&b, crate::tests::past_auto_embed(&png(20, 10))).unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let first = s.execute("file.place", &json!({"path": a.to_string_lossy(), "x": 72, "y": 72, "width": 72})).unwrap();
    let copy = s.execute("transform.move", &json!({"ids": [first["id"]], "dx": 120, "dy": 0, "copy": true})).unwrap();
    let copy_id = ItemId(copy["ids"][0].as_u64().unwrap());
    s.doc_mut().unwrap().selection = Default::default();
    let existing_b = placed(&mut s, json!({"path": b.to_string_lossy(), "x": 280, "y": 72, "width": 72}));
    let assets = s.doc().unwrap().doc.assets.len();

    let r = s.execute("links.relink", &json!({"item": copy_id.0, "path": b.to_string_lossy()})).unwrap();
    assert_eq!(AssetId(r["asset"].as_u64().unwrap()), existing_b, "{r}");
    assert_eq!(s.doc().unwrap().doc.assets.len(), assets, "no second graphic for b.png");
}
