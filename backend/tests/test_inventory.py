from pathlib import Path

import pytest

from filekeeper.core.inventory import scan


def test_scan_counts_files(tmp_path: Path) -> None:
    (tmp_path / "a.txt").write_text("hola", encoding="utf-8")
    sub = tmp_path / "sub"
    sub.mkdir()
    (sub / "b.bin").write_bytes(b"12345")

    entries = list(scan(tmp_path))

    assert {entry.path.name for entry in entries} == {"a.txt", "b.bin"}
    assert sum(entry.size for entry in entries) == 9


def test_scan_skips_ignored_dirs(tmp_path: Path) -> None:
    ignored = tmp_path / "node_modules"
    ignored.mkdir()
    (ignored / "x.js").write_text("x", encoding="utf-8")
    (tmp_path / "ok.txt").write_text("ok", encoding="utf-8")

    entries = list(scan(tmp_path))

    assert [entry.path.name for entry in entries] == ["ok.txt"]


def test_scan_missing_root(tmp_path: Path) -> None:
    with pytest.raises(FileNotFoundError):
        list(scan(tmp_path / "nope"))
