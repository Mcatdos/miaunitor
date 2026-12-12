#!/usr/bin/env bash
set -euo pipefail

DEST="${1:-./dist-cloud}"
mkdir -p "$DEST"

echo "Buscando último build exitoso de Miaunitor en GitHub Actions..."
RUN_ID=$(gh run list --workflow="build.yml" --status=success --limit=1 --json databaseId --jq '.[0].databaseId')

if [ -z "${RUN_ID:-}" ] || [ "$RUN_ID" = "null" ]; then
    echo "No hay ningún build exitoso todavía. Revisa con: gh run list"
    exit 1
fi

echo "Descargando artefacto del run #$RUN_ID..."
rm -f "$DEST/miaunitor" "$DEST/miaunitor.svg"
gh run download "$RUN_ID" -n miaunitor-arch-x86_64 -D "$DEST"
chmod +x "$DEST/miaunitor"
echo "Listo: $DEST/miaunitor"
