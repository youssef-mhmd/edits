# Makes Word-exported PDFs for the corpus (M7: editing text in Word PDFs).
# scripts/gen-word-corpus.py writes the documents as RTF; Word opens each
# and exports it to PDF. Needs Microsoft Word. Output: corpus/files/word/*.pdf
#
#   ./scripts/gen-word-corpus.ps1

$ErrorActionPreference = "Stop"
python -I (Join-Path $PSScriptRoot "gen-word-corpus.py")
$dir = (Resolve-Path (Join-Path $PSScriptRoot "..\corpus\files\word")).Path

$word = New-Object -ComObject Word.Application
$word.Visible = $false
$word.DisplayAlerts = 0
try {
  foreach ($rtf in Get-ChildItem $dir -Filter *.rtf) {
    $pdf = [IO.Path]::ChangeExtension($rtf.FullName, ".pdf")
    # ReadOnly, no conversion dialog, not added to recent files.
    $doc = $word.Documents.Open($rtf.FullName, $false, $true, $false)
    $doc.ExportAsFixedFormat($pdf, 17)
    $doc.Close(0)
    Write-Output "wrote $pdf"
  }
}
finally {
  $word.Quit()
  [System.Runtime.InteropServices.Marshal]::ReleaseComObject($word) | Out-Null
}
