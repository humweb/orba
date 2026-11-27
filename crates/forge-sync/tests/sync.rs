//! Two copies of an app and a real server on a local port: work offline,
//! then reconcile.

use std::time::Duration;

use forge_data::{Database, SyncStore};
use forge_net::{CallError, Client};
use forge_server::{Server, ServerHandle};
use forge_sync::{SyncEndpoint, SyncHub, SyncOutcome, Syncer};
use futures::executor::block_on;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Note {
    text: String,
}

fn note(text: &str) -> Note {
    Note { text: text.into() }
}

fn serve(hub: SyncHub, address: &str) -> ServerHandle {
    Server::new()
        .bearer_tokens([("alice", "alice-token"), ("bob", "bob-token")])
        .endpoint::<SyncEndpoint, _, _>(move |caller, request| {
            let hub = hub.clone();
            async move { hub.exchange(&caller.id, request) }
        })
        .spawn(address)
        .unwrap()
}

fn hub() -> SyncHub {
    SyncHub::new(Database::open_in_memory().unwrap()).unwrap()
}

/// One copy of the app: its own documents, and a way to sync them.
struct Device {
    store: SyncStore,
    syncer: Syncer,
}

impl Device {
    fn new(url: &str, token: &str) -> Self {
        let store = SyncStore::new(Database::open_in_memory().unwrap()).unwrap();
        Self { syncer: Syncer::new(store.clone(), Client::new(url).token(token)), store }
    }

    fn sync(&self) -> SyncOutcome {
        block_on(self.syncer.sync()).expect("the server should be reachable")
    }

    fn notes(&self) -> Vec<(String, String)> {
        self.store.list::<Note>("notes").unwrap().into_iter().map(|(id, note)| (id, note.text)).collect()
    }
}

/// Lets the clock move on, so the next edit is unmistakably later.
fn later() {
    std::thread::sleep(Duration::from_millis(5));
}

fn pairs(notes: &[(&str, &str)]) -> Vec<(String, String)> {
    notes.iter().map(|(id, text)| (id.to_string(), text.to_string())).collect()
}

#[test]
fn work_done_offline_is_kept_and_delivered_once_the_server_is_reachable() {
    // Find a free port, then leave nothing listening on it.
    let address = {
        let probe = serve(hub(), "127.0.0.1:0");
        probe.address().to_string()
    };
    let url = format!("http://{address}");
    let laptop = Device::new(&url, "alice-token");

    // Offline: the app works as usual.
    laptop.store.put("notes", "shopping", &note("milk")).unwrap();
    laptop.store.put("notes", "shopping", &note("milk, eggs")).unwrap();
    laptop.store.put("notes", "idea", &note("a boat")).unwrap();
    assert_eq!(laptop.notes(), pairs(&[("idea", "a boat"), ("shopping", "milk, eggs")]));
    // Syncing fails cleanly and loses nothing.
    let offline = block_on(laptop.syncer.sync());
    assert!(matches!(offline, Err(CallError::Transport(_))), "{offline:?}");
    assert!(laptop.syncer.has_pending());
    assert_eq!(laptop.notes().len(), 2);

    // Back online.
    let _server = serve(hub(), &address);
    assert_eq!(laptop.sync(), SyncOutcome { sent: 2, received: 0 });
    assert!(!laptop.syncer.has_pending());

    // Another copy of the app, signed in as the same person, catches up.
    let phone = Device::new(&url, "alice-token");
    assert_eq!(phone.sync(), SyncOutcome { sent: 0, received: 2 });
    assert_eq!(phone.notes(), laptop.notes());

    // With nothing new, a sync changes nothing in either direction.
    assert_eq!(phone.sync(), SyncOutcome::default());
    assert_eq!(laptop.sync(), SyncOutcome::default());
}

#[test]
fn when_two_copies_edit_the_same_note_offline_the_later_edit_wins_on_both() {
    let server = serve(hub(), "127.0.0.1:0");
    let laptop = Device::new(&server.url(), "alice-token");
    let phone = Device::new(&server.url(), "alice-token");
    laptop.store.put("notes", "plan", &note("original")).unwrap();
    laptop.sync();
    phone.sync();

    // Both go offline and edit the same note; the phone's edit is later.
    laptop.store.put("notes", "plan", &note("laptop's version")).unwrap();
    later();
    phone.store.put("notes", "plan", &note("phone's version")).unwrap();
    // Each also makes a note the other knows nothing of.
    laptop.store.put("notes", "from-laptop", &note("kept")).unwrap();
    phone.store.put("notes", "from-phone", &note("kept")).unwrap();

    // The earlier edit reaches the server first. It still loses.
    laptop.sync();
    phone.sync();
    laptop.sync();

    let expected = pairs(&[("from-laptop", "kept"), ("from-phone", "kept"), ("plan", "phone's version")]);
    assert_eq!(laptop.notes(), expected);
    assert_eq!(phone.notes(), expected);
    assert!(!laptop.syncer.has_pending() && !phone.syncer.has_pending());
}

#[test]
fn the_later_edit_wins_even_when_it_reaches_the_server_first() {
    let server = serve(hub(), "127.0.0.1:0");
    let laptop = Device::new(&server.url(), "alice-token");
    let phone = Device::new(&server.url(), "alice-token");

    laptop.store.put("notes", "plan", &note("earlier, from the laptop")).unwrap();
    later();
    phone.store.put("notes", "plan", &note("later, from the phone")).unwrap();

    // The later edit arrives first; the earlier one must not overwrite it.
    phone.sync();
    let outcome = laptop.sync();
    assert_eq!(outcome, SyncOutcome { sent: 1, received: 1 });
    phone.sync();

    assert_eq!(laptop.notes(), pairs(&[("plan", "later, from the phone")]));
    assert_eq!(phone.notes(), pairs(&[("plan", "later, from the phone")]));
    assert!(!laptop.syncer.has_pending());
}

#[test]
fn deletions_travel_too_and_a_later_edit_brings_a_note_back() {
    let server = serve(hub(), "127.0.0.1:0");
    let laptop = Device::new(&server.url(), "alice-token");
    let phone = Device::new(&server.url(), "alice-token");
    for id in ["keep", "drop", "revive"] {
        laptop.store.put("notes", id, &note("first")).unwrap();
    }
    laptop.sync();
    phone.sync();

    laptop.store.delete("notes", "drop").unwrap();
    // Deleted on the laptop, then edited on the phone: the edit is later.
    laptop.store.delete("notes", "revive").unwrap();
    later();
    phone.store.put("notes", "revive", &note("still wanted")).unwrap();

    laptop.sync();
    phone.sync();
    laptop.sync();

    let expected = pairs(&[("keep", "first"), ("revive", "still wanted")]);
    assert_eq!(laptop.notes(), expected);
    assert_eq!(phone.notes(), expected);
}

#[test]
fn an_edit_made_while_a_sync_is_under_way_is_sent_by_the_next_one() {
    let server = serve(hub(), "127.0.0.1:0");
    let laptop = Device::new(&server.url(), "alice-token");
    let phone = Device::new(&server.url(), "alice-token");
    laptop.store.put("notes", "draft", &note("v1")).unwrap();

    block_on(async {
        // Start the sync: it reads what to send and is now waiting on the server.
        let mut in_flight = Box::pin(laptop.syncer.sync());
        assert!(futures::poll!(&mut in_flight).is_pending());
        laptop.store.put("notes", "draft", &note("v2, typed during the sync")).unwrap();
        let outcome = in_flight.await.unwrap();
        assert_eq!(outcome.sent, 1, "only the first version was on its way");
    });

    assert!(laptop.syncer.has_pending(), "the newer text must still be waiting");
    laptop.sync();
    phone.sync();
    assert_eq!(phone.notes(), pairs(&[("draft", "v2, typed during the sync")]));
}

#[test]
fn each_person_only_ever_receives_their_own_documents() {
    let server = serve(hub(), "127.0.0.1:0");
    let alice = Device::new(&server.url(), "alice-token");
    let bob = Device::new(&server.url(), "bob-token");
    alice.store.put("notes", "diary", &note("alice's secret")).unwrap();
    bob.store.put("notes", "diary", &note("bob's secret")).unwrap();

    alice.sync();
    bob.sync();
    alice.sync();

    assert_eq!(alice.notes(), pairs(&[("diary", "alice's secret")]));
    assert_eq!(bob.notes(), pairs(&[("diary", "bob's secret")]));
    // Without a valid token there is no syncing at all.
    let stranger = Device::new(&server.url(), "wrong");
    assert!(matches!(block_on(stranger.syncer.sync()), Err(CallError::Api(error)) if error.status == 401));
}

#[test]
fn the_server_keeps_everything_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.db");
    let open = || SyncHub::new(Database::open(&path).unwrap()).unwrap();

    let first = serve(open(), "127.0.0.1:0");
    let address = first.address().to_string();
    let laptop = Device::new(&first.url(), "alice-token");
    laptop.store.put("notes", "a", &note("before the restart")).unwrap();
    laptop.sync();
    drop(first);

    let second = serve(open(), &address);
    // The laptop is already up to date and is sent nothing again.
    assert_eq!(laptop.sync(), SyncOutcome::default());
    let phone = Device::new(&second.url(), "alice-token");
    phone.sync();
    assert_eq!(phone.notes(), pairs(&[("a", "before the restart")]));
}

#[test]
fn the_server_can_drop_old_deletion_markers_without_disturbing_what_is_left() {
    let hub = hub();
    let server = serve(hub.clone(), "127.0.0.1:0");
    let laptop = Device::new(&server.url(), "alice-token");
    laptop.store.put("notes", "stays", &note("still here")).unwrap();
    laptop.store.put("notes", "goes", &note("soon gone")).unwrap();
    laptop.sync();
    laptop.store.delete("notes", "goes").unwrap();
    laptop.sync();

    // Recent markers are kept: a copy that has been away a while needs them.
    assert_eq!(hub.forget_deletions(Duration::from_secs(3600)).unwrap(), 0);
    let phone = Device::new(&server.url(), "alice-token");
    phone.sync();
    assert_eq!(phone.notes(), pairs(&[("stays", "still here")]));

    later();
    assert_eq!(hub.forget_deletions(Duration::ZERO).unwrap(), 1);
    assert_eq!(laptop.store.forget_deletions(Duration::ZERO).unwrap(), 1);
    // Syncing carries on as before, and a new copy gets only what exists.
    laptop.store.put("notes", "new", &note("after the cleanup")).unwrap();
    laptop.sync();
    let tablet = Device::new(&server.url(), "alice-token");
    tablet.sync();
    assert_eq!(tablet.notes(), pairs(&[("new", "after the cleanup"), ("stays", "still here")]));
    phone.sync();
    assert_eq!(phone.notes(), tablet.notes());
}
