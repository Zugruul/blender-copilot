<#
.SYNOPSIS
  Starts the portable Windows Blender for the manual validation.

.DESCRIPTION
  Validation helper only. Blender gets its own user folder (BLENDER_USER_RESOURCES,
  BLENDER_USER_SCRIPTS, BLENDER_USER_CONFIG under -UserDir), so the real
  Blender config of this Windows user is never read or changed. XAI_API_KEY,
  ANTHROPIC_API_KEY and OPENAI_API_KEY are removed from the Blender process, so
  no API key can reach the core. -VoiceDir sets BLENDER_COPILOT_VOICE_DIR.
  -Python gives a script to `blender --python`.

  start_blender.ps1 -Blender <blender.exe> -UserDir <folder> [-Fresh] [-VoiceDir <folder>] [-Python <script>]
#>
param(
  [Parameter(Mandatory = $true)][string]$Blender,
  [Parameter(Mandatory = $true)][string]$UserDir,
  [switch]$Fresh,
  [string]$VoiceDir,
  [string]$Python
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $Blender)) { throw "no Blender at $Blender" }
if ($Fresh -and (Test-Path -LiteralPath $UserDir)) {
  # Only a folder named "user" below .blender is ever removed.
  $full = (Resolve-Path -LiteralPath $UserDir).Path
  if ($full -notmatch '\\\.blender\\.+\\user$') { throw "refuse to remove $full" }
  Remove-Item -LiteralPath $full -Recurse -Force
}
New-Item -ItemType Directory -Force -Path "$UserDir\scripts", "$UserDir\config" | Out-Null

$env:BLENDER_USER_RESOURCES = $UserDir
$env:BLENDER_USER_SCRIPTS = "$UserDir\scripts"
$env:BLENDER_USER_CONFIG = "$UserDir\config"
foreach ($key in 'XAI_API_KEY', 'ANTHROPIC_API_KEY', 'OPENAI_API_KEY') {
  Remove-Item "Env:$key" -ErrorAction SilentlyContinue
}
if ($VoiceDir) { $env:BLENDER_COPILOT_VOICE_DIR = $VoiceDir }

$blenderArgs = @()
if ($Python) { $blenderArgs = @('--python', $Python) }
if ($blenderArgs.Count -gt 0) {
  $p = Start-Process -FilePath $Blender -ArgumentList $blenderArgs -WindowStyle Maximized -PassThru
} else {
  $p = Start-Process -FilePath $Blender -WindowStyle Maximized -PassThru
}
Write-Output "Blender pid $($p.Id)"
