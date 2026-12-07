"""Clasificación inicial por extensión y marcas de riesgo.

No decide si un archivo es malicioso: solo señala lo que merece una mirada.
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

CATEGORY_EXTENSIONS: dict[str, frozenset[str]] = {
    "ejecutables": frozenset({".exe", ".msi", ".msix", ".appx"}),
    "documentos": frozenset(
        {
            ".pdf",
            ".doc",
            ".docx",
            ".odt",
            ".xls",
            ".xlsx",
            ".ods",
            ".ppt",
            ".pptx",
            ".odp",
            ".txt",
            ".md",
            ".rtf",
            ".csv",
            ".docm",
            ".xlsm",
            ".pptm",
            ".dotm",
            ".xlam",
        }
    ),
    "imagenes": frozenset(
        {
            ".jpg",
            ".jpeg",
            ".png",
            ".gif",
            ".webp",
            ".bmp",
            ".tif",
            ".tiff",
            ".svg",
            ".heic",
            ".avif",
        }
    ),
    "video": frozenset({".mp4", ".mkv", ".avi", ".mov", ".wmv", ".webm", ".m4v"}),
    "audio": frozenset({".mp3", ".flac", ".wav", ".ogg", ".m4a", ".aac", ".wma"}),
    "comprimidos": frozenset(
        {".zip", ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".tgz"}
    ),
    "codigo": frozenset(
        {
            ".py",
            ".js",
            ".mjs",
            ".cjs",
            ".ts",
            ".tsx",
            ".jsx",
            ".json",
            ".yaml",
            ".yml",
            ".toml",
            ".ini",
            ".rs",
            ".go",
            ".java",
            ".kt",
            ".c",
            ".cpp",
            ".h",
            ".hpp",
            ".cs",
            ".rb",
            ".php",
            ".sql",
            ".sh",
            ".ps1",
        }
    ),
    "discos": frozenset({".iso", ".img", ".vhd", ".vhdx"}),
    "fuentes": frozenset({".ttf", ".otf", ".woff", ".woff2"}),
}

EXECUTABLE_EXTENSIONS = frozenset(
    {
        ".exe",
        ".msi",
        ".msix",
        ".appx",
        ".bat",
        ".cmd",
        ".com",
        ".scr",
        ".pif",
        ".vbs",
        ".vbe",
        ".js",
        ".jse",
        ".wsf",
        ".wsh",
        ".hta",
        ".ps1",
    }
)

MACRO_EXTENSIONS = frozenset({".docm", ".xlsm", ".pptm", ".dotm", ".xlam"})

DECOY_EXTENSIONS = (
    CATEGORY_EXTENSIONS["documentos"]
    | CATEGORY_EXTENSIONS["imagenes"]
    | CATEGORY_EXTENSIONS["video"]
    | CATEGORY_EXTENSIONS["audio"]
    | CATEGORY_EXTENSIONS["comprimidos"]
)


@dataclass(frozen=True, slots=True)
class Classification:
    category: str
    reason: str
    flags: tuple[str, ...] = ()


def classify(path: Path) -> Classification:
    suffixes = tuple(suffix.lower() for suffix in path.suffixes)
    extension = suffixes[-1] if suffixes else ""
    category = next(
        (
            name
            for name, extensions in CATEGORY_EXTENSIONS.items()
            if extension in extensions
        ),
        "otros",
    )

    flags: list[str] = []
    if extension in EXECUTABLE_EXTENSIONS:
        flags.append("ejecutable")
    if (
        len(suffixes) >= 2
        and suffixes[-1] in EXECUTABLE_EXTENSIONS
        and suffixes[-2] in DECOY_EXTENSIONS
    ):
        flags.append("doble_extension")
    if extension in MACRO_EXTENSIONS:
        flags.append("macro")

    reason = f"extensión {extension or '(sin extensión)'}"
    if flags:
        reason += f"; marcas: {', '.join(flags)}"
    return Classification(category=category, reason=reason, flags=tuple(flags))
