# Compile les plugins en WebAssembly (wasm32-wasip2) et crée dist/<id>-<version>.oiplugin.
#
#   .\build.ps1                    # tous les plugins, avec cargo s'il est installé, sinon Docker
#   .\build.ps1 mapstruct jpql     # seulement ceux-là (noms des dossiers de plugins/)
#   .\build.ps1 -Docker            # toujours avec Docker (image rust:1)
param([Parameter(ValueFromRemainingArguments)][string[]]$Plugin, [switch]$Docker)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

if (-not $Plugin) { $Plugin = Get-ChildItem plugins -Directory | ForEach-Object Name }

function Read-Field($file, $field) {
    (Select-String -Path $file -Pattern "^$field = `"(.+)`"").Matches[0].Groups[1].Value
}

$crates = $Plugin | ForEach-Object { Read-Field "plugins/$_/Cargo.toml" "name" }
$cargoArgs = @("build", "--release", "--target", "wasm32-wasip2") + ($crates | ForEach-Object { "-p", $_ })

if ($Docker -or -not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    docker run --rm -v "${PWD}:/src" -w /src rust:1 sh -c "rustup target add wasm32-wasip2 && cargo $($cargoArgs -join ' ')"
} else {
    rustup target add wasm32-wasip2
    cargo @cargoArgs
}
if ($LASTEXITCODE -ne 0) { throw "La compilation a échoué." }

# Des zips avec des chemins en « / » (Compress-Archive de PowerShell 5 écrit des « \ »).
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
New-Item -ItemType Directory -Force dist | Out-Null
foreach ($p in $Plugin) {
    $manifest = "plugins/$p/plugin.toml"
    $id = Read-Field $manifest "id"
    $version = Read-Field $manifest "version"
    $wasm = "target/wasm32-wasip2/release/$((Read-Field "plugins/$p/Cargo.toml" "name") -replace '-', '_').wasm"
    $package = Join-Path $PSScriptRoot "dist/$id-$version.oiplugin"
    Remove-Item $package -ErrorAction SilentlyContinue
    $zip = [System.IO.Compression.ZipFile]::Open($package, "Create")
    try {
        $entries = @(@($manifest, "plugin.toml"), @("LICENSE", "LICENSE"), @($wasm, "dist/plugin.wasm"))
        if (Test-Path "plugins/$p/icons") {
            foreach ($icon in Get-ChildItem "plugins/$p/icons" -File) { $entries += , @("plugins/$p/icons/$($icon.Name)", "icons/$($icon.Name)") }
        }
        foreach ($entry in $entries) {
            [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $PSScriptRoot $entry[0]), $entry[1]) | Out-Null
        }
    } finally {
        $zip.Dispose()
    }
    Write-Host "Paquet créé : dist/$id-$version.oiplugin"
}
