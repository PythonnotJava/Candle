"""Native Candle SQLite regression suite using disposable Python sqlite3 fixtures."""
import argparse
import os
import sqlite3
import subprocess
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
SUFFIX = ".exe" if os.name == "nt" else ""


def fixture(path, setup="", rows=("hello", "烛", "hello")):
    with closing(sqlite3.connect(path)) as db:
        db.executescript("PRAGMA page_size=512; CREATE TABLE items(id INTEGER PRIMARY KEY, name TEXT);")
        db.executemany("INSERT INTO items(name) VALUES (?)", [(name,) for name in rows])
        db.commit()
        db.executescript(setup)


def verify(path):
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)], path
        return db.execute("SELECT * FROM items ORDER BY id").fetchall()


def suite(exe, directory):
    def run(path, sql, error=None):
        before = path.read_bytes()
        env = dict(os.environ, CANDLE_SQLITE_FIXTURE=str(path), CANDLE_SQLITE_STATEMENT=sql)
        result = subprocess.run([exe], cwd=directory, env=env, capture_output=True,
                                encoding="utf-8", timeout=15)
        assert result.returncode == (2 if error else 0), (sql[:100], result)
        if error:
            assert "error=" in result.stdout and error in result.stdout, (sql[:100], result.stdout)
            assert path.read_bytes() == before, (sql[:100], "database changed")
        assert not Path(str(path) + ".candle-tmp").exists()
        verify(path)
        return result.stdout

    data = directory / "data.db"
    fixture(data)
    assert "text:烛" in run(data, "SELECT DISTINCT name FROM items ORDER BY name LIMIT 1 OFFSET 1")
    assert run(data, "SELECT DISTINCT name FROM items").count("text:hello") == 1
    assert "int:1" in run(data, "SELECT LENGTH(name) FROM items WHERE id = 2")
    run(data, "CREATE TABLE more(id INTEGER PRIMARY KEY, value TEXT)")
    run(data, "DROP TABLE more")
    run(data, "INSERT INTO items(name) VALUES ('a'),('b')")
    assert verify(data)[-2:] == [(4, "a"), (5, "b")]
    run(data, "stale")
    run(data, "INSERT INTO items(name) VALUES (-513)")
    assert verify(data)[-1][1] == "-513"
    assert "int:21" in run(data, "SELECT SUM(id) FROM items WHERE id < 7")
    assert "int:7" in run(data, "SELECT id FROM items ORDER BY id DESC LIMIT 1")
    run(data, "UPDATE items SET name = '" + "x" * 600 + "'", "overflow")
    run(data, "DELETE FROM items WHERE id=1 LIMIT 1", "trailing")
    run(data, "CREATE TABLE fail(a TEXT UNIQUE)", "indexes")
    run(data, "DROP INDEX items", "DROP TABLE")

    # Multi-row DML updates the file change counter exactly once per statement.
    bulk = directory / "bulk.db"
    fixture(bulk, rows=["x" * 32] * 140)
    for sql, count in [("UPDATE items SET name = UPPER(name)", 140),
                       ("DELETE FROM items WHERE id > 2", 138)]:
        old = int.from_bytes(bulk.read_bytes()[24:28], "big")
        assert "changes=" + str(count) in run(bulk, sql)
        assert int.from_bytes(bulk.read_bytes()[24:28], "big") == old + 1
    assert verify(bulk) == [(1, "X" * 32), (2, "X" * 32)]

    # A later root page must never cause truncation of another table's leaves.
    multi = directory / "multi.db"
    fixture(multi, "CREATE TABLE tail (v TEXT);"
            "INSERT INTO tail VALUES ('keep');"
            "INSERT INTO items(name) SELECT hex(randomblob(100)) FROM items;")
    expected = verify(multi)
    run(multi, "UPDATE tail SET v='new'")
    assert verify(multi) == expected
    run(multi, "DROP TABLE tail", "non-tail")

    for label, setup, rows, reason in [
        ("indexed", "CREATE INDEX idx ON items(name)", ["a"], "indexes"),
        ("overflow", "", ["a", "b" * 2000], "overflow"),
        ("wal", "PRAGMA journal_mode=WAL", ["a"], "WAL"),
        ("trigger", "CREATE TRIGGER tr AFTER INSERT ON items BEGIN SELECT 1; END;", ["a"], "trigger"),
    ]:
        path = directory / (label + ".db")
        fixture(path, setup, rows)
        assert "text:" + rows[-1] in run(path, "SELECT name FROM items")
        for sql in ["writer", "INSERT INTO items(name) VALUES ('bad')",
                    "UPDATE items SET name='bad' WHERE id=1", "DELETE FROM items",
                    "DROP TABLE items"]:
            run(path, sql, reason)
        if label == "wal":
            run(path, "CREATE TABLE nope(x INTEGER)", reason)
    print("sqlite-regression-ok")


def parallel_reads(compiler, directory, env):
    data = directory / "parallel.db"
    fixture(data, "CREATE TABLE empty(id INTEGER PRIMARY KEY); CREATE TABLE wide(v TEXT);",
            [f"row{i}" for i in range(1, 161)] + ["烛" * 2000])
    with closing(sqlite3.connect(data)) as db:
        db.executemany("INSERT INTO wide VALUES (?)", [("z" * 180,)] * 640)
        db.commit()
    source = ROOT / "examples" / "sqlite_parallel_reads.candle"
    exe = directory / ("parallel" + SUFFIX)
    subprocess.run([compiler, "build", source, "--release", "-o", exe],
                   cwd=directory, env=env, check=True)
    before = data.read_bytes()
    for cap, stress in [(1, False), (2, False), (4, False), (4, True)]:
        config = directory / "candle.json"
        config.write_text('{"parallel":{"max_workers":%d}}' % cap, encoding="utf-8")
        opts = dict(env, CANDLE_SQLITE_FIXTURE=str(data), CANDLE_CONFIG=str(config))
        if stress:
            opts["CANDLE_GC_STRESS"] = "1"
        result = subprocess.run([exe], cwd=directory, env=opts, capture_output=True,
                                encoding="utf-8", timeout=25)
        assert result.returncode == 0 and result.stdout.strip() == "sqlite-parallel-read-ok", result
        assert data.read_bytes() == before
    verify(data)
    print("sqlite-parallel-read-ok")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--exe", type=Path, help="already built sqlite_regression executable")
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + SUFFIX))
    args = parser.parse_args()
    compiler = args.compiler.resolve()
    env = dict(os.environ, CANDLE_LIB=str(ROOT / "pkgs"))
    env.pop("CANDLE_GC_STRESS", None)
    with TemporaryDirectory(prefix="candle-sqlite-") as tmp:
        exe = args.exe
        if not exe:
            exe = Path(tmp) / ("sqlite_regression" + SUFFIX)
            subprocess.run([compiler, "build", ROOT / "examples" / "sqlite_regression.candle",
                            "-o", exe], cwd=tmp, env=env, check=True)
        suite(exe.resolve(), Path(tmp))
        if not args.exe or compiler.exists():
            parallel_reads(compiler, Path(tmp), env)


if __name__ == "__main__":
    main()
