//! S-186 — a database file graphify makes is its owner's alone.
//!
//! The file holds every transcript of every org. SQLite makes a file 0644 less the umask,
//! which on an ordinary machine is 0644: readable by every account on it. `.secret`, the
//! key file beside it, has been made 0600 since S-11; these hold the database to the same
//! at the one moment graphify decides its mode — when it makes it.
//!
//! What is *not* promised, and is asserted here so that it stays a decision: a file that
//! is already there keeps the mode it has.

use graphify::db::Db;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// `graphify demo` on a database path, under a umask of the test's choosing. A test
/// process cannot change its own umask without affecting every other test in it, and the
/// umask is exactly what decided the mode before — so the command is run under a shell
/// that sets it.
fn demo_under(umask: &str, db: &Path) {
    let done = Command::new("sh")
        .arg("-c")
        .arg(format!("umask {umask} && exec \"$0\" demo"))
        .arg(env!("CARGO_BIN_EXE_graphify"))
        .env("GRAPHIFY_DB", db)
        .output()
        .unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

#[test]
fn a_new_database_is_its_owners_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data/graphify.db");
    let db = Db::open(&path).unwrap();
    assert_eq!(mode(&path), 0o600, "mode was {:o}", mode(&path));

    // And it is a database: the schema is there and a row goes in.
    db.create_org("acme").unwrap();
    drop(db);
    let again = Db::open(&path).unwrap();
    let orgs: i64 = again.conn().query_row("SELECT count(*) FROM orgs", [], |r| r.get(0)).unwrap();
    assert_eq!(orgs, 1);
    assert_eq!(mode(&path), 0o600, "opening it again changed it to {:o}", mode(&path));
}

#[test]
fn the_command_makes_it_private_whatever_the_umask() {
    // 022 is the ordinary one. 000 is the widest there is: SQLite's own 0644 came through
    // it untouched. 077 was already private, and is here to show nothing is loosened.
    for umask in ["022", "000", "077", "027"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/graphify.db");
        demo_under(umask, &path);
        assert_eq!(mode(&path), 0o600, "under umask {umask} the mode was {:o}", mode(&path));
    }
}

#[test]
fn the_journal_sqlite_keeps_beside_it_is_private_too() {
    // SQLite writes a rollback journal next to the database while a transaction changes
    // it: the pages as they were, which is to say rows of calls. It makes that file with
    // the database's own mode — so this holds because the database's is 0600, and is
    // here because that is somebody else's behaviour this step relies on.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    let db = Db::open(&path).unwrap();
    let journal = dir.path().join("graphify.db-journal");

    let conn = db.conn();
    conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO orgs (name, created_at) VALUES ('acme', datetime('now'));")
        .unwrap();
    // Filling more than the page cache makes SQLite write to the file before the commit,
    // and for that the journal has to be on disk.
    conn.execute_batch("CREATE TABLE filler (x); PRAGMA cache_size = 1;").unwrap();
    for _ in 0..200 {
        conn.execute("INSERT INTO filler VALUES (zeroblob(4000))", []).unwrap();
    }
    assert!(journal.exists(), "no journal was written, so nothing was checked");
    assert_eq!(mode(&journal), 0o600, "the journal's mode was {:o}", mode(&journal));
    conn.execute_batch("ROLLBACK;").unwrap();
    assert_eq!(mode(&path), 0o600);
}

#[test]
fn a_file_that_is_already_there_keeps_the_mode_it_has() {
    // Somebody chose these, or an earlier graphify did. Tightening one from here would
    // also take away the only sign that it had been readable; loosening one is never
    // right. Neither happens: the mode of a file graphify did not make is not graphify's.
    for chosen in [0o644, 0o640, 0o660, 0o600, 0o666] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graphify.db");
        std::fs::write(&path, b"").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(chosen)).unwrap();

        let db = Db::open(&path).unwrap();
        db.create_org("acme").unwrap();
        assert_eq!(mode(&path), chosen, "a file at {chosen:o} became {:o}", mode(&path));
    }

    // One with a schema in it, made the way every database before this step was.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    drop(Db::open(&path).unwrap());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let db = Db::open(&path).unwrap();
    db.create_org("acme").unwrap();
    assert_eq!(mode(&path), 0o644);
    drop(db);

    // And one nobody may write to. It opens, as it did: there is nothing to migrate, so
    // nothing has to be written, and the file is not opened for writing just to find out
    // that it exists.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
    let db = Db::open(&path).unwrap();
    let orgs: i64 = db.conn().query_row("SELECT count(*) FROM orgs", [], |r| r.get(0)).unwrap();
    assert_eq!(orgs, 1);
    assert_eq!(mode(&path), 0o444);
}

/// The locks the kernel says this process holds on a file, as `TYPE start end`. `None`
/// where the kernel keeps no such list to read (anything but Linux).
///
/// The list is not a snapshot. It is walked while the other tests in this binary take and
/// drop locks on databases of their own, and an entry can be passed over, or met twice,
/// on the way through. So it is read several times and an entry seen in any reading
/// counts: a lock that has really been given up is in none of them.
fn locks_held_here(path: &Path) -> Option<std::collections::BTreeSet<String>> {
    use std::os::unix::fs::MetadataExt as _;
    let inode = format!(":{}", std::fs::metadata(path).unwrap().ino());
    let me = std::process::id().to_string();
    let mut out = std::collections::BTreeSet::new();
    for _ in 0..5 {
        let listed = std::fs::read_to_string("/proc/locks").ok()?;
        out.extend(
            listed
                .lines()
                .map(|line| line.split_whitespace().collect::<Vec<_>>())
                .filter(|f| f.len() == 8 && f[1] == "POSIX" && f[4] == me && f[5].ends_with(&inode))
                .map(|f| format!("{} {} {}", f[3], f[6], f[7])),
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    Some(out)
}

#[test]
fn opening_it_again_gives_up_no_lock_this_process_holds_on_it() {
    // Closing any descriptor on a file releases every lock the process holds on that
    // file. That is the operating system's rule, and the reason nothing but SQLite may
    // open a live database: a handle opened "just to look" and dropped takes SQLite's
    // locks with it, silently, and the next writer in another process walks in. So the
    // code that makes the file must never open one that is already there. Here another
    // connection of this process is in the middle of a write, and opening the database
    // again must leave its locks where they are.
    //
    // The kernel's own list of locks is the witness, where there is one.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    let first = Db::open(&path).unwrap();
    first
        .conn()
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO orgs (name, created_at) VALUES ('acme', datetime('now'));")
        .unwrap();

    let Some(before) = locks_held_here(&path) else {
        eprintln!("this system keeps no list of file locks to read: not checked");
        return;
    };
    if before.is_empty() {
        eprintln!("the list of file locks does not show this process's own: not checked");
        return;
    }
    assert!(before.iter().any(|lock| lock.starts_with("WRITE ")), "{before:?}");

    let second = Db::open(&path).unwrap();
    assert_eq!(
        locks_held_here(&path).unwrap(),
        before,
        "opening the database again gave up the locks of the connection that was writing"
    );
    drop(second);
    assert_eq!(locks_held_here(&path).unwrap(), before);
    first.conn().execute_batch("COMMIT;").unwrap();
    let orgs: i64 = first.conn().query_row("SELECT count(*) FROM orgs", [], |r| r.get(0)).unwrap();
    assert_eq!(orgs, 1);
}

#[test]
fn a_link_to_a_file_not_there_yet_gets_a_private_file_where_it_leads() {
    // `data/graphify.db` as a link onto a volume, made before the first run. SQLite
    // follows it and makes the file at the far end; so must whatever makes it private,
    // or the one arrangement where the file is made somewhere else is the one left 0644.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    std::fs::create_dir_all(dir.path().join("volume")).unwrap();
    let real = dir.path().join("volume/real.db");
    let link = dir.path().join("data/graphify.db");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    let db = Db::open(&link).unwrap();
    db.create_org("acme").unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link was replaced");
    assert_eq!(mode(&real), 0o600, "the file the link leads to was {:o}", mode(&real));

    // The same through two links, the second one relative — as `ln -s` usually makes them.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    std::fs::create_dir_all(dir.path().join("volume")).unwrap();
    std::os::unix::fs::symlink("../volume/hop.db", dir.path().join("data/graphify.db")).unwrap();
    std::os::unix::fs::symlink("real.db", dir.path().join("volume/hop.db")).unwrap();
    drop(Db::open(dir.path().join("data/graphify.db")).unwrap());
    let real = dir.path().join("volume/real.db");
    assert_eq!(mode(&real), 0o600, "through two links the file was {:o}", mode(&real));
}

#[test]
fn a_link_that_leads_back_to_itself_is_an_error_and_not_a_loop() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.db");
    let b = dir.path().join("b.db");
    std::os::unix::fs::symlink(&b, &a).unwrap();
    std::os::unix::fs::symlink(&a, &b).unwrap();
    let Err(error) = Db::open(&a) else { panic!("a link in a circle was opened") };
    let said = format!("{error:#}");
    assert!(said.contains("a.db"), "{said}");
}

#[test]
fn a_file_that_cannot_be_made_private_is_not_made_at_all() {
    // If the file cannot be made the way it has to be, that is the error — and not a
    // reason to step aside and let SQLite make it its own way. A name longer than a name
    // may be is a failure that happens to everybody, root included.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("{}.db", "x".repeat(300)));
    let Err(error) = Db::open(&path) else { panic!("a file with a 300-character name was made") };
    let said = format!("{error:#}");
    assert!(said.starts_with("creating "), "{said}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// `graphify demo` run in `dir` with the database named `name`, as the environment names it.
fn demo_named(dir: &Path, name: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_graphify"))
        .arg("demo")
        .current_dir(dir)
        .env("GRAPHIFY_DB", name)
        .output()
        .unwrap()
}

/// What is in a folder, by name, sorted.
fn holds(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn a_name_that_is_no_file_leaves_no_file_behind() {
    // Names SQLite reads as something other than a file at that path: a database in
    // memory and a temporary one, each by its plain name and by an address. What a
    // command does with them is what it did before. It must not start leaving an empty
    // file called `:memory:` in the folder it was run from, and it must not start
    // refusing an address because no file is behind it — none is meant to be.
    for name in [":memory:", "", "file::memory:", "file:held?mode=memory", "file:"] {
        let dir = tempfile::tempdir().unwrap();
        let done = demo_named(dir.path(), name);
        assert!(done.status.success(), "{name:?}: {}", String::from_utf8_lossy(&done.stderr));
        assert_eq!(holds(dir.path()), Vec::<String>::new(), "GRAPHIFY_DB={name:?}");
    }
}

#[test]
fn a_database_named_by_an_address_is_opened_and_never_made() {
    // `file:x.db` is an address, and SQLite reads it for itself: which file, with what
    // parameters. So the file behind it is not one that can be made private first — and
    // what SQLite makes, it makes 0644. Not there: refused, and nothing is made, by
    // SQLite or by us, not even a folder named after the address. `mode=rwc` asks SQLite
    // to make it anyway, and may not.
    for name in ["file:x.db", "file:sub/x.db", "file:x.db?mode=rwc"] {
        let dir = tempfile::tempdir().unwrap();
        let done = demo_named(dir.path(), name);
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(!done.status.success(), "GRAPHIFY_DB={name:?} made a database");
        assert!(said.contains("never made") && said.contains("by its path"), "{said}");
        assert_eq!(holds(dir.path()), Vec::<String>::new(), "GRAPHIFY_DB={name:?}");
    }

    // There, because it was made by its path: the address opens it, as it always did,
    // and the mode it was made with is the mode it keeps.
    let dir = tempfile::tempdir().unwrap();
    let made = demo_named(dir.path(), "x.db");
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    assert_eq!(mode(&dir.path().join("x.db")), 0o600);
    let opened = demo_named(dir.path(), "file:x.db");
    assert!(opened.status.success(), "{}", String::from_utf8_lossy(&opened.stderr));
    assert_eq!(holds(dir.path()), ["x.db"]);
    assert_eq!(mode(&dir.path().join("x.db")), 0o600);
}

#[test]
fn a_folder_that_cannot_be_written_to_is_said_so_by_name() {
    // The file cannot be made, and the reason names it. Not run as root, which may write
    // anywhere and so proves nothing.
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let probe = std::fs::write(locked.join("probe"), b"");
    if probe.is_ok() {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        return;
    }
    let Err(error) = Db::open(locked.join("graphify.db")) else { panic!("a database was made in a folder nobody may write to") };
    let said = format!("{error:#}");
    assert!(said.contains("graphify.db"), "{said}");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn opening_for_reading_makes_nothing() {
    // S-170's promise, restated beside the code that now makes a file: the read-only
    // open still never does.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    assert!(Db::open_read_only(&path).is_err());
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
