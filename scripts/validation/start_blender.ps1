<#
.SYNOPSIS
  Starts the portable Windows Blender for the manual validation.

.DESCRIPTION
  Validation helper only. Blender gets its own user folder (BLENDER_USER_RESOURCES,
  BLENDER_USER_SCRIPTS, BLENDER_USER_CONFIG under -UserDir), so the real
  Blender config of this Windows user is never read or changed. XAI_API_KEY is
  removed from the Blender process, so the no-key path is what runs.

  start_blender.ps1 -Blender <blender.exe> -UserDir <folder> [-Fresh]
#>
param(
  [Parameter(Mandatory = $true)][string]$Blender,
  [Parameter(Mandatory = $true)][string]$UserDir,
  [switch]$Fresh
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
Remove-Item Env:XAI_API_KEY -ErrorAction SilentlyContinue

$p = Start-Process -FilePath $Blender -WindowStyle Maximized -PassThru
Write-Output "Blender pid $($p.Id)"
