from pathlib import Path

from filekeeper.core.rules import classify


def test_pdf_is_document() -> None:
    result = classify(Path("factura.pdf"))
    assert result.category == "documentos"
    assert result.flags == ()


def test_double_extension_is_flagged() -> None:
    result = classify(Path("factura.pdf.exe"))
    assert result.category == "ejecutables"
    assert "doble_extension" in result.flags


def test_tar_gz_is_archive_without_flags() -> None:
    result = classify(Path("backup.tar.gz"))
    assert result.category == "comprimidos"
    assert result.flags == ()


def test_macro_is_flagged() -> None:
    result = classify(Path("planilla.xlsm"))
    assert result.category == "documentos"
    assert "macro" in result.flags
