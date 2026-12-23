$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
$out = Join-Path $root "out"
New-Item -ItemType Directory -Force $out | Out-Null

$browser = @(
  "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
  "C:\Program Files\Google\Chrome\Application\chrome.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $browser) { throw "Edge or Chrome not found" }

$page = ([Uri](Join-Path $root "render.html")).AbsoluteUri

$banner = "&hz=0.72&mx=0.84&my=0.24&fx=0.12&ly=0.43"
$jobs = @(
  @{ name = "background-1920x1080"; w = 1920; h = 1080; px = 5; logo = "none"; extra = "" },
  @{ name = "background-3840x2160"; w = 3840; h = 2160; px = 10; logo = "none"; extra = "" },
  @{ name = "banner-x-1500x500"; w = 1500; h = 500; px = 4; logo = "wordmark"; lw = 0.5; extra = $banner },
  @{ name = "banner-youtube-2560x1440"; w = 2560; h = 1440; px = 5; logo = "wordmark"; lw = 0.42; extra = "&seed=11&hz=0.6&mx=0.86&my=0.45&fx=0.14&ly=0.45&clear=0.28,0.37,0.72,0.6&tag=The%20free%20Minecraft%20PvP%20client%2C%20**built%20in%20Rust**.&tag2=MAKOCLIENT.COM&ty=0.515&ts=0.0175" },
  @{ name = "banner-discord-960x540"; w = 960; h = 540; px = 3; logo = "wordmark"; lw = 0.66; extra = $banner },
  @{ name = "og-image-1200x630"; w = 1200; h = 630; px = 4; logo = "wordmark"; lw = 0.6; extra = "&hz=0.72&mx=0.9&my=0.17&fx=0.12&ly=0.36&tag=The%20**%231%20PvP%20optimized%20client**%2C%20built%20in%20Rust.&tag2=MAKOCLIENT.COM&ty=0.53&ts=0.034" },
  @{ name = "avatar-1080x1080"; w = 1080; h = 1080; px = 6; logo = "shark"; lw = 0.62; extra = "&hz=0.74&mx=0.78&my=0.16&fx=0.2&ly=0.44" }
)

$profile = Join-Path $env:TEMP "mako-export-profile"
foreach ($j in $jobs) {
  $query = "w=$($j.w)&h=$($j.h)&px=$($j.px)&logo=$($j.logo)"
  if ($j.lw) { $query += "&lw=$($j.lw)" }
  $query += $j.extra
  $file = Join-Path $out "$($j.name).png"
  & $browser --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 `
    --allow-file-access-from-files --user-data-dir="$profile" --virtual-time-budget=3000 `
    --window-size="$($j.w),$($j.h)" --screenshot="$file" "$page`?$query" 2>$null | Out-Null
  if (Test-Path $file) { Write-Output "ok   $($j.name)" } else { Write-Output "FAIL $($j.name)" }
}
