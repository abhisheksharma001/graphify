"""The brain's writes, against the engine's real schema.

Every other test file here builds its tables by hand, with the columns its module names.
That is right for them and it leaves one thing unproved: `engine/migrations/` is what a
real `graphify.db` is made of, and since `0005_call_org_key.sql` it has triggers in it —
a row keyed to a call must say whose call it is, or the insert is refused. The brain
writes two of those tables through a connection with an authorizer on it (`db.py`), and a
trigger is exactly the kind of thing an authorizer has opinions about.

So this file applies the engine's migrations, in order, and then does what the brain
does: stores a wave of labels, turns verdicts into matches, and writes a pattern with its
labels. No model is involved in any of it.
"""

import sqlite3
from pathlib import Path

import pytest

from graphify_brain import daily, db as database, label as labelling

MIGRATIONS = Path(__file__).resolve().parents[2] / "engine" / "migrations"


@pytest.fixture
def engine_db(tmp_path):
    """A database as the engine makes one: every migration, in the order it runs them."""
    path = tmp_path / "graphify.db"
    conn = sqlite3.connect(path)
    for file in sorted(MIGRATIONS.glob("*.sql")):
        conn.executescript(file.read_text())
    conn.executescript(
        """
        INSERT INTO orgs (id, name) VALUES (1, 'acme'), (2, 'globex');
        INSERT INTO patterns (id, org_id, name) VALUES (7, 2, 'asks for a person');
        INSERT INTO calls (id, org_id, transcript) VALUES ('shared', 1, 'user: ours'),
                                                          ('shared', 2, 'user: theirs');
        """
    )
    conn.commit()
    conn.close()
    return path


def test_every_migration_was_applied(engine_db):
    """The fixture is only worth anything if it is the whole schema. Named here so that a
    migration added later is either picked up or is the reason this fails."""
    names = [f.name for f in sorted(MIGRATIONS.glob("*.sql"))]

    assert names[0] == "0001_init.sql"
    assert "0005_call_org_key.sql" in names
    triggers = sqlite3.connect(engine_db).execute("SELECT count(*) FROM sqlite_master WHERE type = 'trigger'").fetchone()
    assert triggers[0] >= 3


def test_the_brain_stores_labels_and_matches_through_the_engines_triggers(engine_db):
    """The two writes `daily` makes, over the brain's own writable connection. Each row
    lands with the org of the pattern it belongs to."""
    conn = database.read_write(engine_db)
    pattern = daily.Pattern(
        id=7, org_id=2, name="asks for a person", criterion="c", plan={},
        model="sonnet", mode="full", cap_usd=1.0, assistant_ids=[],
    )
    labels = [{"call_id": "shared", "match": True, "evidence": "user: theirs"}]

    labelling._write(conn, 7, 2, labels)
    daily._store(conn, pattern, labels)
    conn.close()

    plain = sqlite3.connect(engine_db)
    assert plain.execute("SELECT pattern_id, org_id, call_id FROM pattern_labels").fetchall() == [(7, 2, "shared")]
    assert plain.execute("SELECT pattern_id, org_id, call_id, source FROM pattern_matches").fetchall() == [
        (7, 2, "shared", "llm")
    ]


def test_a_row_that_does_not_say_whose_call_it_is_about_is_refused(engine_db):
    """What the triggers are for. A writer that forgot the org gets an error on the spot,
    not a row the next purge deletes as an orphan."""
    conn = database.read_write(engine_db)

    for table in ("pattern_labels", "pattern_matches"):
        with pytest.raises(sqlite3.DatabaseError, match="org_id is required"):
            conn.execute(f"INSERT INTO {table} (pattern_id, call_id) VALUES (7, 'shared')")
    conn.close()
