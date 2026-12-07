import os
from datetime import datetime
from pathlib import Path

import pytest

from filekeeper import cli
from filekeeper.config import Settings
from filekeeper.core.inventory import FileEntry
from filekeeper.modules.downloads.organize import (
    OrganizeConfig,
    collect,
    decide,
    plan_organize,
)


@pytest.fixture
def downloads(tmp_path: Path) -> Path:
    root = tmp_path / "Descargas"
    root.mkdir()
    return root


@pytest.fixture
def settings(tmp_path: Path, downloads: Path) -> Settings:
    return Settings(data_dir=tmp_path, db_path=tmp_path / "fk.db", downloads_root=downloads)


@pytest.fixture
def config(settings: Settings) -> OrganizeConfig:
    return OrganizeConfig.from_settings(settings)


def _entry(path: Path) -> FileEntry:
    stat_result = path.stat()
    return FileEntry(
        path=path, size=stat_result.st_size, mtime_ns=stat_result.st_mtime_ns
    )


def _set_year(path: Path, year: int) -> None:
    timestamp = datetime(year, 5, 1, 12).timestamp()
    os.utime(path, (timestamp, timestamp))


def test_decide_clasifica_por_categoria_y_anio(
    downloads: Path, config: OrganizeConfig
) -> None:
    pdf = downloads / "factura.pdf"
    pdf.write_text("x", encoding="utf-8")
    _set_year(pdf, 2024)

    decision = decide(_entry(pdf), config)

    assert decision.destination == (
        downloads / "Clasificado" / "documentos" / "2024" / "factura.pdf"
    )
    assert decision.category == "documentos"
    assert decision.flags == ()
    assert decision.suspicious is False


def test_decide_manda_doble_extension_a_sospechosos(
    downloads: Path, config: OrganizeConfig
) -> None:
    trampa = downloads / "factura.pdf.exe"
    trampa.write_text("x", encoding="utf-8")

    decision = decide(_entry(trampa), config)

    assert decision.destination == downloads / "Revisar" / "Sospechosos" / trampa.name
    assert decision.suspicious is True
    assert "doble_extension" in decision.flags


def test_decide_no_manda_un_ejecutable_solo_a_sospechosos(
    downloads: Path, config: OrganizeConfig
) -> None:
    instalador = downloads / "setup.exe"
    instalador.write_text("x", encoding="utf-8")

    decision = decide(_entry(instalador), config)

    assert decision.category == "ejecutables"
    assert decision.destination.parent.parent == downloads / "Clasificado" / "ejecutables"
    assert decision.suspicious is False
    assert "ejecutable" in decision.flags


def test_decide_manda_un_documento_con_macros_a_sospechosos(
    downloads: Path, config: OrganizeConfig
) -> None:
    macro = downloads / "contrato.docm"
    macro.write_text("x", encoding="utf-8")

    decision = decide(_entry(macro), config)

    assert decision.destination.parent == downloads / "Revisar" / "Sospechosos"
    assert decision.suspicious is True


def test_decide_manda_un_error_de_lectura_a_revisar_errores(
    downloads: Path, config: OrganizeConfig
) -> None:
    entry = FileEntry(
        path=downloads / "raro.bin", size=0, mtime_ns=0, error="OSError: bloqueado"
    )

    decision = decide(entry, config)

    assert decision.destination == downloads / "Revisar" / "Errores" / "raro.bin"
    assert decision.category == "error"


def test_decide_sospechoso_gana_sobre_duplicado(
    downloads: Path, config: OrganizeConfig
) -> None:
    macro = downloads / "contrato.docm"
    macro.write_text("x", encoding="utf-8")

    decision = decide(_entry(macro), config, duplicate=True, sha256="abc")

    assert decision.destination == downloads / "Revisar" / "Sospechosos" / macro.name
    assert decision.duplicate is True
    assert decision.sha256 == "abc"


def test_collect_ignora_temporales(
    downloads: Path, config: OrganizeConfig
) -> None:
    (downloads / "ok.txt").write_text("x", encoding="utf-8")
    (downloads / "pelicula.mp4.crdownload").write_text("x", encoding="utf-8")
    (downloads / "video.part").write_text("x", encoding="utf-8")

    entries, skipped = collect(downloads, config)

    assert [entry.path.name for entry in entries] == ["ok.txt"]
    assert {item.path.name for item in skipped} == {
        "pelicula.mp4.crdownload",
        "video.part",
    }


def test_collect_no_entra_en_subcarpetas_por_defecto(
    downloads: Path, config: OrganizeConfig
) -> None:
    (downloads / "arriba.txt").write_text("x", encoding="utf-8")
    sub = downloads / "sub"
    sub.mkdir()
    (sub / "adentro.txt").write_text("x", encoding="utf-8")

    entries, _ = collect(downloads, config)

    assert [entry.path.name for entry in entries] == ["arriba.txt"]

    recursive, _ = collect(downloads, config, recursive=True)

    assert {entry.path.name for entry in recursive} == {"arriba.txt", "adentro.txt"}


def test_collect_no_toca_clasificado_ni_revisar(
    downloads: Path, config: OrganizeConfig
) -> None:
    (downloads / "nuevo.txt").write_text("x", encoding="utf-8")
    clasificado = downloads / "Clasificado" / "documentos" / "2024"
    clasificado.mkdir(parents=True)
    (clasificado / "viejo.pdf").write_text("x", encoding="utf-8")
    revisar = downloads / "Revisar" / "Sospechosos"
    revisar.mkdir(parents=True)
    (revisar / "sospechoso.exe").write_text("x", encoding="utf-8")

    entries, _ = collect(downloads, config, recursive=True)

    assert [entry.path.name for entry in entries] == ["nuevo.txt"]


def test_plan_organize_no_imprime_y_no_toca_el_disco(
    downloads: Path, config: OrganizeConfig, capsys
) -> None:
    pdf = downloads / "factura.pdf"
    pdf.write_text("x", encoding="utf-8")

    snapshot = plan_organize(downloads, config)

    assert len(snapshot.plan.items) == 1
    assert snapshot.decisions[0].destination.name == "factura.pdf"
    assert snapshot.skipped == ()
    assert capsys.readouterr().out == ""
    assert not (downloads / "Clasificado").exists()


def test_plan_organize_rechaza_una_ruta_ya_clasificada(
    downloads: Path, config: OrganizeConfig
) -> None:
    managed = downloads / "Clasificado" / "x.txt"
    managed.parent.mkdir(parents=True)
    managed.write_text("x", encoding="utf-8")

    with pytest.raises(ValueError, match="ya está dentro"):
        plan_organize(managed, config)


def test_cli_organize_dry_run_no_mueve(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    pdf = downloads / "factura.pdf"
    pdf.write_text("hola", encoding="utf-8")

    code = cli.main(["organize"])
    out = capsys.readouterr().out

    assert code == 0
    assert pdf.exists()
    assert not (downloads / "Clasificado").exists()
    assert not settings.db_path.exists()
    assert "factura.pdf" in out
    assert "Dry-run" in out


def test_cli_organize_usa_la_raiz_explicita(
    tmp_path: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    otra = tmp_path / "OtraDescarga"
    otra.mkdir()
    archivo = otra / "a.txt"
    archivo.write_text("x", encoding="utf-8")

    code = cli.main(["organize", "--root", str(otra)])
    out = capsys.readouterr().out

    assert code == 0
    assert archivo.exists()
    assert "a.txt" in out
    assert "Clasificado" in out


def test_cli_organize_apply_y_undo(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    pdf = downloads / "factura.pdf"
    pdf.write_text("hola", encoding="utf-8")

    code = cli.main(["organize", "--apply"])
    out = capsys.readouterr().out

    destination = (
        downloads
        / "Clasificado"
        / "documentos"
        / str(datetime.now().year)
        / "factura.pdf"
    )
    assert code == 0
    assert not pdf.exists()
    assert destination.read_text(encoding="utf-8") == "hola"
    assert "movidos" in out
    assert "filekeeper undo 1" in out

    code = cli.main(["undo", "1"])
    out = capsys.readouterr().out

    assert code == 0
    assert pdf.exists()
    assert not destination.exists()
    assert "deshechos" in out


def test_cli_organize_manda_doble_extension_a_revisar(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    trampa = downloads / "factura.pdf.exe"
    trampa.write_text("x", encoding="utf-8")

    code = cli.main(["organize", "--apply"])
    capsys.readouterr()

    assert code == 0
    assert (downloads / "Revisar" / "Sospechosos" / trampa.name).exists()
    assert not (downloads / "Clasificado").exists()


def test_cli_organize_manda_el_duplicado_del_lote_a_revisar(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    viejo = downloads / "a.txt"
    nuevo = downloads / "b.txt"
    viejo.write_text("mismo contenido", encoding="utf-8")
    nuevo.write_text("mismo contenido", encoding="utf-8")
    timestamp = datetime(2024, 1, 1, 12).timestamp()
    os.utime(viejo, (timestamp, timestamp))

    code = cli.main(["organize", "--apply"])
    out = capsys.readouterr().out

    assert code == 0
    assert (downloads / "Clasificado" / "documentos" / "2024" / "a.txt").exists()
    assert (downloads / "Revisar" / "Duplicados" / "b.txt").exists()
    assert not viejo.exists()
    assert not nuevo.exists()
    assert "duplicado de a.txt" in out


def test_cli_organize_detecta_duplicado_ya_clasificado(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    archivado = downloads / "Clasificado" / "documentos" / "1999" / "factura.pdf"
    archivado.parent.mkdir(parents=True)
    archivado.write_text("pdf", encoding="utf-8")
    candidato = downloads / "factura.pdf"
    candidato.write_text("pdf", encoding="utf-8")

    code = cli.main(["organize", "--apply"])
    capsys.readouterr()

    assert code == 0
    assert archivado.read_text(encoding="utf-8") == "pdf"
    assert (downloads / "Revisar" / "Duplicados" / "factura.pdf").exists()
    assert not candidato.exists()


def test_cli_organize_no_mueve_los_archivados_de_un_grupo(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    directorio = downloads / "Clasificado" / "documentos" / "1999"
    directorio.mkdir(parents=True)
    viejo = directorio / "viejo.pdf"
    nuevo = directorio / "nuevo.pdf"
    viejo.write_text("pdf", encoding="utf-8")
    nuevo.write_text("pdf", encoding="utf-8")
    timestamp = datetime(2023, 1, 1, 12).timestamp()
    os.utime(viejo, (timestamp, timestamp))
    candidato = downloads / "copia.pdf"
    candidato.write_text("pdf", encoding="utf-8")

    code = cli.main(["organize", "--apply"])
    capsys.readouterr()

    assert code == 0
    assert viejo.exists()
    assert nuevo.exists()
    assert (downloads / "Revisar" / "Duplicados" / "copia.pdf").exists()
    assert not candidato.exists()


def test_cli_organize_skip_destination_no_compara_con_lo_clasificado(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    archivado = downloads / "Clasificado" / "documentos" / "1999" / "factura.pdf"
    archivado.parent.mkdir(parents=True)
    archivado.write_text("pdf", encoding="utf-8")
    candidato = downloads / "factura.pdf"
    candidato.write_text("pdf", encoding="utf-8")

    code = cli.main(["organize", "--skip-destination", "--apply"])
    capsys.readouterr()

    destino = (
        downloads
        / "Clasificado"
        / "documentos"
        / str(datetime.now().year)
        / "factura.pdf"
    )
    assert code == 0
    assert destino.exists()
    assert not (downloads / "Revisar" / "Duplicados").exists()


def test_cli_organize_undo_devuelve_el_duplicado(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    viejo = downloads / "a.txt"
    nuevo = downloads / "b.txt"
    viejo.write_text("igual", encoding="utf-8")
    nuevo.write_text("igual", encoding="utf-8")
    timestamp = datetime(2024, 1, 1, 12).timestamp()
    os.utime(viejo, (timestamp, timestamp))

    cli.main(["organize", "--apply"])
    capsys.readouterr()
    code = cli.main(["undo", "1"])
    capsys.readouterr()

    assert code == 0
    assert viejo.read_text(encoding="utf-8") == "igual"
    assert nuevo.read_text(encoding="utf-8") == "igual"


def test_cli_organize_rechaza_archivo_fuera_de_la_raiz(
    tmp_path: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    outside = tmp_path / "otro.txt"
    outside.write_text("x", encoding="utf-8")

    code = cli.main(["organize", str(outside)])
    out = capsys.readouterr().out

    assert code == 1
    assert "fuera_de_raiz" in out
    assert outside.exists()


def test_cli_organize_rechaza_una_ruta_ya_clasificada(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)
    managed = downloads / "Clasificado" / "x.txt"
    managed.parent.mkdir(parents=True)
    managed.write_text("x", encoding="utf-8")

    code = cli.main(["organize", str(managed)])
    out = capsys.readouterr().out

    assert code == 1
    assert "ya está dentro" in out
    assert managed.exists()


def test_cli_organize_ruta_inexistente(
    downloads: Path, settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)

    code = cli.main(["organize", str(downloads / "nope.txt")])
    out = capsys.readouterr().out

    assert code == 1
    assert "No se pudo leer" in out


def test_cli_organize_sin_archivos(
    settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)

    code = cli.main(["organize", "--apply"])
    out = capsys.readouterr().out

    assert code == 0
    assert "No hay archivos" in out


def test_cli_undo_id_inexistente(
    settings: Settings, monkeypatch, capsys
) -> None:
    monkeypatch.setattr(cli, "get_settings", lambda: settings)

    code = cli.main(["undo", "99"])
    out = capsys.readouterr().out

    assert code == 1
    assert "No existe la operación 99" in out
