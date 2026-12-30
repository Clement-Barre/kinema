# Teste, compile et publie Kinema depuis ce PC, sans GitHub Actions.
#   sans option : tests, compilation et installeur dans dist\ ; rien n'est publié.
#   -Publier    : depuis main à jour, construit puis crée la release GitHub.
# Il faut Rust, GitHub CLI (gh, connecté) et Inno Setup 6.
param([switch]$Publier)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

function Invoke-Step($what, [scriptblock]$cmd) {
    Write-Host "== $what"
    # Cargo écrit sa progression sur la sortie d'erreur : seul le code de retour compte.
    $ErrorActionPreference = 'Continue'
    & $cmd
    if ($LASTEXITCODE -ne 0) { throw "$what : echec (code $LASTEXITCODE)" }
}

$v = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$tag = "v$v"
$notes = "docs/notes/$tag.md"

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (!$iscc) { throw 'Inno Setup 6 absent : winget install --id JRSoftware.InnoSetup --exact' }

if ($Publier) {
    # D'anciennes étiquettes locales diffèrent de celles de GitHub : on ne les récupère pas.
    Invoke-Step 'Récupération' { git fetch -q --no-tags origin }
    if ((git rev-parse --abbrev-ref HEAD) -ne 'main') { throw 'Publier depuis main seulement.' }
    if ((git rev-parse HEAD) -ne (git rev-parse origin/main)) { throw "main n'est pas à jour avec GitHub." }
    if (git status --porcelain) { throw 'Des fichiers sont modifiés ou non suivis.' }
    if ((gh release list --json tagName --jq '.[].tagName') -contains $tag) { throw "$tag est déjà publiée." }
    if (!(Test-Path $notes)) { throw "Notes de version absentes : $notes" }
}

Invoke-Step 'Tests' { cargo test --release }
Invoke-Step 'Compilation' { cargo build --release }
Invoke-Step 'Installeur' { & $iscc /Qp "/DAppVersion=$v" installer\kinema.iss }

$setup = "dist\KinemaSetup-$v.exe"
$portable = "dist\kinema-$v-portable.exe"
Copy-Item target\release\kinema.exe $portable -Force

if (!$Publier) { Write-Host "Installeur (non publié) : $setup"; return }

Invoke-Step 'Publication' { gh release create $tag $setup $portable --title "Kinema $v" --notes-file $notes --target (git rev-parse HEAD) --latest }
Write-Host "Version $v publiée."
