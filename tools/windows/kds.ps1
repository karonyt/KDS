# KDS（Karon Dedicated Server）を Windows で、ビルドから起動・アップデートまで行う。start.bat・update.bat から呼ばれる。
#   kds.ps1 start   … exe が無ければ、要るソフトを取ってきてビルドしてから起動する
#   kds.ps1 update  … GitHub から最新のソースを取り、ビルドし直して exe を差し替える（server フォルダの中は触らない）
#   kds.ps1 build   … ビルドだけ
# 引数: -Bds <BDS 1.26.66.1 のフォルダか zip>（手元の BDS を使う）・-AcceptEula（BDS を取るときの同意を聞かない）・-Clean（data を作り直す）
# 要るソフト（Rust・MinGW・Python・Go・JDK・BDS）は全部 .kds-cache フォルダに置く。管理者の権限は要らない。PC の設定（PATH など）は変えない。
param([string]$Action = "start", [string]$Bds = "", [switch]$AcceptEula, [switch]$Clean)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$Repo = Split-Path (Split-Path $PSScriptRoot)
$Cache = Join-Path $Repo ".kds-cache"
$Server = Join-Path $Repo "server"
$Tools = Join-Path $Cache "tools"
$BdsVersion = "1.26.66.1"
$Py = @{ Url = "https://www.python.org/ftp/python/3.13.17/python-3.13.17-embed-amd64.zip"; Sha = "9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38" }
$MinGW = @{ Url = "https://github.com/brechtsanders/winlibs_mingw/releases/download/16.2.0posix-23.1.3-14.0.0-msvcrt-r3/winlibs-x86_64-posix-seh-gcc-16.2.0-mingw-w64msvcrt-14.0.0-r3.zip"; Sha = "62af32ea58acdea1318ea5dd8eb7017eaee694dd40b269d52a59c769dcfefb82" }
$RustupUrl = "https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe"
$BdsUrl = "https://www.minecraft.net/bedrockdedicatedserver/bin-win/bedrock-server-$BdsVersion.zip"
$Ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) kds-build"

function Say($s) { Write-Host ""; Write-Host "== $s" -ForegroundColor Cyan }
function Fail($s) { Write-Host ""; Write-Host "失敗: $s" -ForegroundColor Red; exit 1 }

function Get-File($url, $out, $sha) {
    if (-not (Test-Path $out)) {
        New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
        Write-Host "取ってくる: $url"
        try { Invoke-WebRequest -Uri $url -OutFile "$out.part" -UserAgent $Ua -UseBasicParsing } catch { Fail "取れない: $url（$($_.Exception.Message)）" }
        Move-Item -Force "$out.part" $out
    }
    if ($sha -and ((Get-FileHash -Algorithm SHA256 $out).Hash.ToLower() -ne $sha)) { Remove-Item $out; Fail "中身が違う（sha256 が合わない）: $url" }
    return $out
}

function Expand-To($zip, $dest) {
    New-Item -ItemType Directory -Force $dest | Out-Null
    & tar.exe -xf $zip -C $dest
    if ($LASTEXITCODE -ne 0) { Expand-Archive -Force $zip $dest }
}

function Ensure-Python {
    $exe = Join-Path $Tools "python\python.exe"
    if (-not (Test-Path $exe)) {
        Say "Python を用意する"
        Expand-To (Get-File $Py.Url (Join-Path $Cache "dl\python-embed.zip") $Py.Sha) (Join-Path $Tools "python")
    }
    return $exe
}

function Ensure-MinGW {
    $bin = Join-Path $Tools "mingw64\bin"
    if (-not (Test-Path (Join-Path $bin "gcc.exe"))) {
        Say "C コンパイラ（MinGW-w64）を用意する（約 280MB）"
        Expand-To (Get-File $MinGW.Url (Join-Path $Cache "dl\mingw.zip") $MinGW.Sha) $Tools
    }
    return $bin
}

function Ensure-Rust {
    $env:RUSTUP_HOME = Join-Path $Cache "rustup"
    $env:CARGO_HOME = Join-Path $Cache "cargo"
    $cargo = Join-Path $env:CARGO_HOME "bin\cargo.exe"
    if (-not (Test-Path $cargo)) {
        Say "Rust を用意する"
        $init = Join-Path $Cache "dl\rustup-init.exe"
        Remove-Item -ErrorAction SilentlyContinue $init
        $sha = (Invoke-WebRequest -Uri "$RustupUrl.sha256" -UserAgent $Ua -UseBasicParsing).Content
        if ($sha -is [byte[]]) { $sha = [Text.Encoding]::ASCII.GetString($sha) }
        Get-File $RustupUrl $init $sha.Substring(0, 64) | Out-Null
        & $init -y --no-modify-path --profile minimal --default-host x86_64-pc-windows-gnu --default-toolchain stable
        if ($LASTEXITCODE -ne 0) { Fail "Rust を入れられない" }
    }
    return (Split-Path $cargo)
}

function Ensure-Bds {
    if ($Bds) {
        if (Test-Path $Bds -PathType Container) { return (Resolve-Path $Bds).Path }
        $d = Join-Path $Cache "bds-from-zip"
        if (-not (Test-Path (Join-Path $d "bedrock_server.exe"))) { Expand-To $Bds $d }
        return $d
    }
    $d = Join-Path $Cache "bds-$BdsVersion"
    if (Test-Path (Join-Path $d "bedrock_server.exe")) { return $d }
    Say "公式の Bedrock Dedicated Server $BdsVersion を取ってくる（ビルドに使うデータを、ここから取り出す）"
    if (-not $AcceptEula) {
        Write-Host "BDS を取ってくるには、次の 2 つに同意する必要があります:"
        Write-Host "  Minecraft 使用許諾契約（EULA）: https://www.minecraft.net/eula"
        Write-Host "  Microsoft プライバシー ステートメント: https://go.microsoft.com/fwlink/?LinkId=521839"
        $a = Read-Host "同意しますか？ (y/N)"
        if ($a -notmatch "^[yY]") { Fail "同意が無いので BDS を取らずに止めました（手元の BDS を使うなら -Bds <フォルダ>）" }
    }
    Expand-To (Get-File $BdsUrl (Join-Path $Cache "dl\bedrock-server-$BdsVersion.zip") $null) $d
    if (-not (Test-Path (Join-Path $d "bedrock_server.exe"))) { Fail "BDS の zip に bedrock_server.exe が無い" }
    return $d
}

# data/ が今のソースで作ったものか（作る道具が変わったら作り直す）
function Data-Stamp {
    $files = @(Get-ChildItem -Recurse -File (Join-Path $Repo "tools\build-all")) | Sort-Object FullName
    $s = ($files | ForEach-Object { (Get-FileHash -Algorithm SHA256 $_.FullName).Hash }) -join ""
    $sha = [Security.Cryptography.SHA256]::Create()
    return [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::ASCII.GetBytes($s))).Replace("-", "")
}

function Build {
    $py = Ensure-Python
    $mingw = Ensure-MinGW
    $cargoBin = Ensure-Rust
    $data = Join-Path $Repo "data"
    $stampFile = Join-Path $data ".kds-stamp"
    $stamp = Data-Stamp
    if ($Clean -or -not (Test-Path $stampFile) -or ((Get-Content $stampFile -Raw).Trim() -ne $stamp)) {
        $bdsDir = Ensure-Bds
        Say "data を作る（BDS を一度だけ起こします。ファイアウォールの許可を聞かれたら「許可」を押してください。10 分ほど）"
        & $py -X utf8 (Join-Path $Repo "tools\build-all\build_all.py") --bds $bdsDir --cache $Cache --out $data
        if ($LASTEXITCODE -ne 0) { Fail "data を作れなかった（上のメッセージを見てください）" }
        Set-Content -Encoding ASCII $stampFile $stamp
    }
    Say "KDS をビルドする（初回は 10〜20 分）"
    $env:PATH = "$cargoBin;$mingw;$env:PATH"
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    Push-Location $Repo
    try { & cargo build --release; $code = $LASTEXITCODE } finally { Pop-Location }
    if ($code -ne 0) { Fail "ビルドに失敗した（上のメッセージを見てください）" }
    New-Item -ItemType Directory -Force $Server | Out-Null
    foreach ($e in "karo-server.exe", "karo-world.exe") { Copy-Item -Force (Join-Path $Repo "target\release\$e") $Server }
    foreach ($dll in "libwinpthread-1.dll", "libgcc_s_seh-1.dll", "libstdc++-6.dll") {
        $p = Join-Path $mingw $dll
        if (Test-Path $p) { Copy-Item -Force $p $Server }
    }
    Say "できた: $Server\karo-server.exe"
}

function Update-Source {
    Say "GitHub から最新のソースを取ってくる"
    if ((Test-Path (Join-Path $Repo ".git")) -and (Get-Command git -ErrorAction SilentlyContinue)) {
        & git -C $Repo pull --ff-only
        if ($LASTEXITCODE -ne 0) { Fail "git pull に失敗した" }
        return
    }
    $zip = Join-Path $Cache "dl\kds-main.zip"
    Remove-Item -ErrorAction SilentlyContinue $zip
    Get-File "https://github.com/karonyt/KDS/archive/refs/heads/main.zip" $zip $null | Out-Null
    $tmp = Join-Path $Cache "update"
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmp
    Expand-To $zip $tmp
    $src = Get-ChildItem $tmp -Directory | Select-Object -First 1
    $keep = @("server", ".kds-cache", "data", "target")
    foreach ($item in Get-ChildItem -Force $src.FullName) {
        if ($keep -contains $item.Name) { continue }
        Copy-Item -Recurse -Force $item.FullName $Repo
    }
    Remove-Item -Recurse -Force $tmp
}

function Start-Server {
    $exe = Join-Path $Server "karo-server.exe"
    if (-not (Test-Path $exe)) { Build }
    Say "KDS を起動する（止めるときは stop と打つ。ワールドは server\worlds\<server.properties の level-name>）"
    Push-Location $Server
    try { & $exe } finally { Pop-Location }
}

switch ($Action) {
    "start" { Start-Server }
    "build" { Build }
    "update" { Update-Source; Build; Say "アップデートできた。start.bat で起動してください" }
    default { Fail "知らない操作: $Action（start・build・update）" }
}
