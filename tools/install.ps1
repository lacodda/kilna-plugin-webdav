# kilna-plugin-webdav installer for Windows:
#   irm https://raw.githubusercontent.com/lacodda/kilna-plugin-webdav/main/tools/install.ps1 | iex
$ErrorActionPreference = "Stop"

$repo = "lacodda/kilna-plugin-webdav"

# The tag comes from the /releases/latest redirect rather than the REST API:
# unauthenticated API calls are capped at 60 per hour per IP, and an installer
# that fails because someone else on the same address ran it is no installer.
# $env:KILNA_PLUGIN_WEBDAV_VERSION pins a specific release.
$tag = $env:KILNA_PLUGIN_WEBDAV_VERSION
if (-not $tag) {
    $request = [Net.HttpWebRequest]::Create("https://github.com/$repo/releases/latest")
    $request.AllowAutoRedirect = $false
    $request.UserAgent = "kilna-plugin-webdav-installer"
    try {
        $response = $request.GetResponse()
        $tag = ($response.Headers["Location"] -split "/")[-1]
        $response.Close()
    } catch {
        throw "Cannot resolve the latest release of ${repo}: $($_.Exception.Message)"
    }
}
if (-not $tag -or $tag -notmatch '^v\d') {
    throw "Cannot resolve the latest release of $repo - set `$env:KILNA_PLUGIN_WEBDAV_VERSION to a tag like v0.1.0"
}

# kilna looks for plugins in the plugins folder beside its workspace.
$dir = if ($env:KILNA_PLUGIN_WEBDAV_DIR) { $env:KILNA_PLUGIN_WEBDAV_DIR } else { Join-Path $env:APPDATA "com.lacodda.kilna\plugins" }
$name = "kilna-plugin-webdav-$tag-x86_64-pc-windows-msvc"
$url = "https://github.com/$repo/releases/download/$tag/$name.zip"
$tmp = Join-Path ([IO.Path]::GetTempPath()) "kilna-plugin-webdav-install-$([guid]::NewGuid())"
New-Item -ItemType Directory -Force $tmp | Out-Null

try {
    Write-Host "Downloading $url"
    Invoke-WebRequest $url -OutFile (Join-Path $tmp "plugin.zip")
    Expand-Archive (Join-Path $tmp "plugin.zip") -DestinationPath $tmp -Force
    $exe = Get-ChildItem $tmp -Recurse -Filter "kilna-plugin-webdav.exe" | Select-Object -First 1
    if (-not $exe) { throw "The release archive holds no kilna-plugin-webdav.exe" }
    New-Item -ItemType Directory -Force $dir | Out-Null
    Copy-Item $exe.FullName $dir -Force
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "Installed kilna-plugin-webdav $tag to $dir\kilna-plugin-webdav.exe"
Write-Host "In kilna, choose WebDAV under Settings > Files > Cloud."
