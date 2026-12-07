import hashlib
from pathlib import Path

from filekeeper.core import hashing
from filekeeper.core.hashing import sha256_file


def test_sha256_coincide_con_hashlib(tmp_path: Path) -> None:
    path = tmp_path / "a.txt"
    path.write_bytes(b"hola mundo")

    result = sha256_file(path)

    assert result.sha256 == hashlib.sha256(b"hola mundo").hexdigest()
    assert result.size == 10
    assert result.stable is True


def test_sha256_archivo_vacio(tmp_path: Path) -> None:
    path = tmp_path / "vacio.bin"
    path.write_bytes(b"")

    result = sha256_file(path)

    assert result.sha256 == hashlib.sha256(b"").hexdigest()
    assert result.size == 0
    assert result.stable is True


def test_stable_false_si_el_archivo_crece_durante_la_lectura(
    tmp_path: Path, monkeypatch
) -> None:
    path = tmp_path / "crece.bin"
    path.write_bytes(b"a")
    real_file_digest = hashlib.file_digest

    def file_digest_que_agranda(handle, algorithm):
        with path.open("ab") as other:
            other.write(b"b")
        return real_file_digest(handle, algorithm)

    monkeypatch.setattr(hashing.hashlib, "file_digest", file_digest_que_agranda)

    result = sha256_file(path)

    assert result.stable is False
    assert result.size == 1
