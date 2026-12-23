use serde_json::json;

use super::*;
use crate::fake::Fake;
use crate::protocol::Stop;

fn ask(fake: &Fake, command: &str, subject: &Value) -> Result<Vec<Entry>, String> {
    answer(&mut fake.server(), Words::English, command, subject).map_err(|fault| fault.said)
}

fn put(fake: &Fake, body: &[u8], remote: &str) -> Result<Vec<Entry>, String> {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("take.wav");
    std::fs::write(&local, body).unwrap();
    ask(
        fake,
        "put",
        &json!({ "local": local, "remote": remote, "size": body.len() }),
    )
}

/// The files of a folder: a name, and what it holds.
type Files = Vec<(String, Vec<u8>)>;

/// Bring `remote` back: the answer, and what is in the folder it came to.
fn get(fake: &Fake, remote: &str) -> (Result<Vec<Entry>, String>, Files) {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("back").join("take.wav.part");
    let answer = ask(fake, "get", &json!({ "remote": remote, "local": local }));
    let there = std::fs::read_dir(dir.path().join("back")).map_or(Vec::new(), |read| {
        read.flatten()
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    std::fs::read(entry.path()).unwrap(),
                )
            })
            .collect()
    });
    (answer, there)
}

const LONG: &[u8] = b"low tide, high tide, low";

#[test]
fn a_file_goes_up_with_its_folders_and_takes_its_place_whole() {
    let fake = Fake::default();
    let there = put(&fake, b"tide", "/Dusk/2030-12/Ночь + 1.wav").unwrap();
    assert_eq!(there, [Entry::file("/Dusk/2030-12/Ночь + 1.wav", 4)]);
    assert_eq!(
        fake.paths(),
        ["/Dusk", "/Dusk/2030-12", "/Dusk/2030-12/Ночь + 1.wav"]
    );
    assert_eq!(fake.asked("PUT /Dusk/2030-12/.Ночь + 1.wav.kilna"), 1);
    put(&fake, b"tide", "/top.wav").unwrap();
    assert_eq!(fake.body("/top.wav"), b"tide");
}

#[test]
fn a_file_there_already_is_not_sent_again_nor_written_over() {
    let fake = Fake::holding(&[("/a.wav", b"tide")]);
    fake.folder("/b.wav");
    assert_eq!(
        put(&fake, b"tide", "/a.wav").unwrap(),
        [Entry::file("/a.wav", 4)]
    );
    assert!(
        put(&fake, b"another", "/a.wav")
            .unwrap_err()
            .contains("/a.wav")
    );
    assert!(
        put(&fake, b"tide", "/b.wav")
            .unwrap_err()
            .contains("/b.wav")
    );
    assert_eq!(fake.asked("PUT"), 0);
}

#[test]
fn a_busy_server_and_a_dropped_line_are_asked_again() {
    let fake = Fake::default();
    fake.0.borrow_mut().drops = 2;
    fake.0.borrow_mut().busy = 2;
    put(&fake, b"tide", "/a.wav").unwrap();
    assert_eq!(fake.paths(), ["/a.wav"]);

    fake.0.borrow_mut().drops = usize::MAX;
    assert_eq!(
        put(&fake, b"tide", "/b.wav").unwrap_err(),
        "nas.example does not answer: the line dropped"
    );
    // No other file would go either: kilna is told to rest its queue.
    let mut server = fake.server();
    let stopped = answer(
        &mut server,
        Words::English,
        "stat",
        &json!({ "remote": "/a" }),
    );
    assert_eq!(stopped.unwrap_err().stop, Some(Stop::Unreachable));
}

#[test]
fn a_file_that_arrived_with_its_answer_lost_is_there() {
    let fake = Fake::default();
    fake.0.borrow_mut().mute_put = true;
    put(&fake, b"tide", "/a.wav").unwrap();
    assert_eq!(fake.paths(), ["/a.wav"]);
}

#[test]
fn a_file_that_arrived_short_is_taken_away() {
    let fake = Fake::default();
    fake.0.borrow_mut().short_put = 1;
    let refused = put(&fake, b"tide", "/a.wav").unwrap_err();
    assert!(refused.contains("did not arrive at its size"), "{refused}");
    assert_eq!(fake.paths(), Vec::<String>::new());
}

#[test]
fn a_file_comes_back_under_its_name_and_nothing_beside_it() {
    let fake = Fake::holding(&[("/Dusk/a.wav", LONG), ("/empty.txt", b"")]);
    let (answer, there) = get(&fake, "/Dusk/a.wav");
    assert_eq!(answer.unwrap(), []);
    assert_eq!(there, [("take.wav.part".to_owned(), LONG.to_vec())]);
    let (answer, there) = get(&fake, "/empty.txt");
    answer.unwrap();
    assert_eq!(there[0].1, b"");
}

#[test]
fn a_download_cut_short_goes_on_or_begins_again() {
    for no_ranges in [false, true] {
        let fake = Fake::holding(&[("/a.wav", LONG)]);
        fake.0.borrow_mut().cut_after = Some(7);
        fake.0.borrow_mut().no_ranges = no_ranges;
        let (answer, there) = get(&fake, "/a.wav");
        answer.unwrap();
        assert_eq!(there, [("take.wav.part".to_owned(), LONG.to_vec())]);
        assert_eq!(fake.asked("GET"), if no_ranges { 3 } else { 2 });
    }
}

#[test]
fn a_file_that_is_not_there_is_said_so() {
    let (answer, there) = get(&Fake::default(), "/a.wav");
    assert_eq!(answer.unwrap_err(), "There is no /a.wav on the server.");
    assert_eq!(there, []);
}

#[test]
fn a_listing_goes_into_every_folder_and_leaves_out_what_is_on_its_way() {
    let fake = Fake::holding(&[
        ("/Dusk/a b.wav", b"1"),
        ("/Dusk/v1/takes/c & d.wav", b"333"),
        ("/Dusk/v1/.e.wav.kilna", b"1"),
        ("/Dusk 2/e.wav", b"1"),
    ]);
    let mut listed = ask(&fake, "list", &json!({ "remote": "/Dusk/" })).unwrap();
    listed.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        listed,
        [
            Entry::file("/Dusk/a b.wav", 1),
            Entry::folder("/Dusk/v1"),
            Entry::folder("/Dusk/v1/takes"),
            Entry::file("/Dusk/v1/takes/c & d.wav", 3),
        ]
    );
    assert_eq!(
        ask(&fake, "list", &json!({ "remote": "/Dawn" })),
        Ok(vec![])
    );
    assert_eq!(
        ask(&fake, "list", &json!({ "remote": "/" })).unwrap().len(),
        7
    );
}

#[test]
fn a_file_a_folder_and_nothing_are_told_apart() {
    let fake = Fake::holding(&[("/Dusk/a.wav", b"1")]);
    for strict in [false, true] {
        fake.0.borrow_mut().strict_slash = strict;
        let stat = |remote: &str| ask(&fake, "stat", &json!({ "remote": remote })).unwrap();
        assert_eq!(stat("/Dusk/a.wav"), [Entry::file("/Dusk/a.wav", 1)]);
        assert_eq!(stat("/Dusk"), [Entry::folder("/Dusk")]);
        assert_eq!(stat("/Dus"), []);
    }
}

#[test]
fn a_file_moves_without_coming_down_and_never_onto_another() {
    let fake = Fake::holding(&[("/a.wav", b"tide"), ("/taken.wav", b"other")]);
    let moved =
        |from: &str, to: &str| ask(&fake, "move", &json!({ "from": from, "to": to })).unwrap();
    assert_eq!(
        moved("/a.wav", "/old/v1/a.wav"),
        [Entry::file("/old/v1/a.wav", 4)]
    );
    assert_eq!(
        fake.paths(),
        ["/old", "/old/v1", "/old/v1/a.wav", "/taken.wav"]
    );
    assert_eq!(fake.asked("GET"), 0);
    assert_eq!(
        moved("/old/v1/a.wav", "/taken.wav"),
        [Entry::file("/taken.wav", 5)]
    );
    assert_eq!(fake.body("/taken.wav"), b"other");
}

/// Deleting a folder over WebDAV takes all it holds: a path kilna means as
/// a file, and a folder that filled up meanwhile, are never deleted so.
#[test]
fn a_folder_with_anything_in_it_is_never_deleted() {
    let fake = Fake::holding(&[("/Dusk/v1/takes/a.wav", b"1")]);
    fake.folder("/Dusk/v2/old/deep");
    assert!(ask(&fake, "remove", &json!({ "remote": "/Dusk/v1" })).is_err());
    let prune = |remote: &str| {
        ask(
            &fake,
            "prune",
            &json!({ "remote": remote, "above": "/Dusk" }),
        )
    };
    assert_eq!(prune("/Dusk/v1/takes").unwrap(), []);
    assert_eq!(
        prune("/Dusk/v2/old").unwrap(),
        [],
        "a folder in it is something"
    );
    assert_eq!(
        prune("/Dusk/v1/takes/a.wav").unwrap(),
        [],
        "a file is no folder"
    );
    assert_eq!(
        prune("/Dusk/v2/old/deep").unwrap(),
        [
            Entry::folder("/Dusk/v2/old/deep"),
            Entry::folder("/Dusk/v2/old"),
            Entry::folder("/Dusk/v2")
        ]
    );
    for outside in ["/Dusk", "/Dusk 2/v1"] {
        assert_eq!(
            prune(outside).unwrap_err(),
            Words::English.bad_subject("above")
        );
    }
    ask(
        &fake,
        "remove",
        &json!({ "remote": "/Dusk/v1/takes/a.wav" }),
    )
    .unwrap();
    assert_eq!(fake.paths(), ["/Dusk", "/Dusk/v1", "/Dusk/v1/takes"]);
    ask(&fake, "remove", &json!({ "remote": "/Dusk/gone.wav" })).unwrap();
}

#[test]
fn a_stopped_transfer_leaves_nothing_behind() {
    let fake = Fake::holding(&[("/v1/.a.wav.kilna", b"ti"), ("/v1/b.wav", b"1")]);
    let stopped =
        json!({ "command": "put", "subject": { "local": "a.wav", "remote": "/v1/a.wav" } });
    ask(&fake, "cancel", &stopped).unwrap();
    assert_eq!(fake.paths(), ["/v1", "/v1/b.wav"]);

    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("a.wav.part");
    std::fs::write(landing_of(&local), b"ha").unwrap();
    let stopped = json!({ "command": "get", "subject": { "local": local, "remote": "/a.wav" } });
    ask(&fake, "cancel", &stopped).unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_command_without_its_subject_asks_the_server_nothing() {
    let fake = Fake::default();
    for (command, subject, missing) in [
        ("remove", json!({ "remote": "/" }), "remote"),
        ("get", json!({ "remote": "/a.wav" }), "local"),
        ("move", json!({ "from": "/a.wav", "to": "/" }), "to"),
        ("cancel", json!({ "command": "list" }), "command"),
    ] {
        assert_eq!(
            ask(&fake, command, &subject).unwrap_err(),
            Words::English.bad_subject(missing)
        );
    }
    assert!(
        ask(&fake, "share", &Value::Null)
            .unwrap_err()
            .contains("share")
    );
    assert_eq!(fake.asked(""), 0);
}
