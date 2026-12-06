<#
.SYNOPSIS
  Starts the portable Windows Blender for the manual validation.

.DESCRIPTION
  Validation helper only. Blender gets its own user folder (BLENDER_USER_RESOURCES,
  BLENDER_USER_SCRIPTS, BLENDER_USER_CONFIG under -UserDir), so the real
  Blender config of this Windows user is never read or changed. The key and
  endpoint variables that the core knows (crates/copilot-core/src/backend/mod.rs,
  SECRET_VARS and SUBSCRIPTION_ENV_DENY) are removed from the Blender process,
  so none of them reaches the core. -VoiceDir sets BLENDER_COPILOT_VOICE_DIR.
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
$keyVars = 'XAI_API_KEY', 'ANTHROPIC_API_KEY', 'ANTHROPIC_AUTH_TOKEN', 'ANTHROPIC_BASE_URL',
  'CLAUDE_CODE_USE_BEDROCK', 'CLAUDE_CODE_USE_VERTEX', 'CLAUDE_CODE_USE_FOUNDRY',
  'OPENAI_API_KEY', 'CODEX_API_KEY', 'OPENAI_BASE_URL'
foreach ($key in $keyVars) {
  Remove-Item "Env:$key" -ErrorAction SilentlyContinue
}
if ($VoiceDir) { $env:BLENDER_COPILOT_VOICE_DIR = $VoiceDir }

$blenderArgs = @()
# Start-Process joins -ArgumentList with spaces and does not quote: quote the path.
if ($Python) { $blenderArgs = @('--python', "`"$Python`"") }
if ($blenderArgs.Count -gt 0) {
  $p = Start-Process -FilePath $Blender -ArgumentList $blenderArgs -WindowStyle Maximized -PassThru
} else {
  $p = Start-Process -FilePath $Blender -WindowStyle Maximized -PassThru
}
Write-Output "Blender pid $($p.Id)"
