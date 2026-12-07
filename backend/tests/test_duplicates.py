from pathlib import Path

from filekeeper.core import duplicates
from filekeeper.core.duplicates import find_duplicates
from filekeeper.core.hashing import HashResult
from filekeeper.core.inventory import FileEntry


def _entry(path: Path) -> FileEntry:
    stat_result = path.stat()
    return FileEntry(
        path=path, size=stat_result.st_size, mtime_ns=stat_result.st_mtime_ns
    )


def test_detecta_dos_archivos_identicos(tmp_path: Path) -> None:
    first = tmp_path / "a.txt"
    second = tmp_path / "b.txt"
    first.write_text("mismo contenido", encoding="utf-8")
    second.write_text("mismo contenido", encoding="utf-8")

    scan = find_duplicates([_entry(first), _entry(second)])

    assert len(scan.groups) == 1
    group = scan.groups[0]
    assert group.files == (first, second)
    assert group.keeper == first
    assert group.copies == (second,)
    assert scan.hashed == 2


def test_no_agrupa_contenido_distinto_del_mismo_tamano(tmp_path: Path) -> None:
    first = tmp_path / "a.txt"
    second = tmp_path / "b.txt"
    first.write_text("aaaa", encoding="utf-8")
    second.write_text("bbbb", encoding="utf-8")

    scan = find_duplicates([_entry(first), _entry(second)])

    assert scan.groups == ()
    assert scan.hashed == 2
    assert len(scan.hashes) == 2


def test_no_hashea_tamanos_unicos(tmp_path: Path) -> None:
    first = tmp_path / "a.txt"
    second = tmp_path / "b.txt"
    first.write_text("uno", encoding="utf-8")
    second.write_text("dosdos", encoding="utf-8")

    scan = find_duplicates([_entry(first), _entry(second)])

    assert scan.groups == ()
    assert scan.hashed == 0
    assert scan.hashes == {}


def test_no_agrupa_archivos_vacios(tmp_path: Path) -> None:
    first = tmp_path / "a.txt"
    second = tmp_path / "b.txt"
    first.write_text("", encoding="utf-8")
    second.write_text("", encoding="utf-8")

    scan = find_duplicates([_entry(first), _entry(second)])

    assert scan.groups == ()
    assert scan.hashed == 0


def test_conserva_el_mas_antiguo(tmp_path: Path) -> None:
    first = tmp_path / "nuevo.txt"
    second = tmp_path / "viejo.txt"
    first.write_text("igual", encoding="utf-8")
    second.write_text("igual", encoding="utf-8")
    first_entry = _entry(first)
    second_entry = _entry(second)
    # El archivo más viejo es el segundo.
    older = FileEntry(
        path=second_entry.path, size=second_entry.size, mtime_ns=1
    )

    scan = find_duplicates([first_entry, older])

    assert scan.groups[0].keeper == second


def test_conserva_el_que_ya_esta_en_el_archivo(tmp_path: Path) -> None:
    candidato = tmp_path / "Descargas" / "factura.pdf"
    candidato.parent.mkdir()
    candidato.write_text("pdf", encoding="utf-8")
    archivado = tmp_path / "Clasificado" / "factura.pdf"
    archivado.parent.mkdir()
    archivado.write_text("pdf", encoding="utf-8")

    scan = find_duplicates(
        [_entry(candidato)], archive=[_entry(archivado)]
    )

    assert len(scan.groups) == 1
    assert scan.groups[0].keeper == archivado
    assert scan.groups[0].copies == (candidato,)
    assert candidato in scan.duplicate_paths


def test_grupo_con_dos_archivados_deja_solo_el_candidato_como_copia(
    tmp_path: Path,
) -> None:
    primero = tmp_path / "Clasificado" / "viejo.pdf"
    segundo = tmp_path / "Clasificado" / "nuevo.pdf"
    primero.parent.mkdir()
    primero.write_text("pdf", encoding="utf-8")
    segundo.write_text("pdf", encoding="utf-8")
    candidato = tmp_path / "Descargas" / "copia.pdf"
    candidato.parent.mkdir()
    candidato.write_text("pdf", encoding="utf-8")
    primer_entry = FileEntry(
        path=primero, size=3, mtime_ns=1
    )
    segundo_entry = _entry(segundo)
    candidato_entry = _entry(candidato)

    scan = find_duplicates(
        [candidato_entry], archive=[primer_entry, segundo_entry]
    )

    assert len(scan.groups) == 1
    group = scan.groups[0]
    assert group.keeper == primero
    assert set(group.copies) == {segundo, candidato}
    # Así lo filtra el CLI: del grupo, solo el candidato se puede mover.
    assert scan.duplicate_paths & {candidato} == {candidato}


def test_no_reporta_duplicados_que_ya_vivian_en_el_archivo(
    tmp_path: Path,
) -> None:
    first = tmp_path / "Clasificado" / "a.pdf"
    second = tmp_path / "Clasificado" / "b.pdf"
    first.parent.mkdir()
    first.write_text("pdf", encoding="utf-8")
    second.write_text("pdf", encoding="utf-8")

    scan = find_duplicates([], archive=[_entry(first), _entry(second)])

    assert scan.groups == ()


def test_archivo_ilegible_no_rompe_el_grupo(tmp_path: Path, monkeypatch) -> None:
    first = tmp_path / "a.txt"
    second = tmp_path / "b.txt"
    first.write_text("igual", encoding="utf-8")
    second.write_text("igual", encoding="utf-8")
    real = duplicates.sha256_file

    def sha256_que_falla(path: Path):
        if path == first:
            raise PermissionError(13, "sin permisos", str(path))
        return real(path)

    monkeypatch.setattr(duplicates, "sha256_file", sha256_que_falla)

    scan = find_duplicates([_entry(first), _entry(second)])

    assert scan.groups == ()
    assert len(scan.warnings) == 1
    assert scan.warnings[0][0] == first
    assert "PermissionError" in scan.warnings[0][1]


def test_archivo_inestable_queda_fuera(tmp_path: Path, monkeypatch) -> None:
    first = tmp_path / "a.txt"
    second = tmp_path / "b.txt"
    first.write_text("igual", encoding="utf-8")
    second.write_text("igual", encoding="utf-8")
    real = duplicates.sha256_file

    def sha256_inestable(path: Path):
        result = real(path)
        if path == first:
            return HashResult(
                sha256=result.sha256,
                size=result.size,
                mtime_ns=result.mtime_ns,
                stable=False,
            )
        return result

    monkeypatch.setattr(duplicates, "sha256_file", sha256_inestable)

    scan = find_duplicates([_entry(first), _entry(second)])

    assert scan.groups == ()
    assert scan.warnings[0][0] == first
    assert "cambió" in scan.warnings[0][1]
