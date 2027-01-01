param(
    [string]$HermesHome = $(if ($env:HERMES_HOME) { $env:HERMES_HOME } else { Join-Path $env:LOCALAPPDATA "hermes" }),
    [string]$AgSkillsRoot = "G:\hermes-desktop\.agent\skills"
)

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$SourceSkillsDir = Join-Path (Split-Path -Parent $ScriptDir) "skills"

if (-not (Test-Path $SourceSkillsDir)) {
    throw "Universal skills source directory not found: $SourceSkillsDir"
}

$HermesUniversalDir = Join-Path $HermesHome "skills\universal"
$AgUniversalDir = Join-Path $AgSkillsRoot "universal"

New-Item -ItemType Directory -Force -Path $HermesUniversalDir | Out-Null
New-Item -ItemType Directory -Force -Path $AgUniversalDir | Out-Null

$SkillDirs = Get-ChildItem -Path $SourceSkillsDir -Directory | Where-Object {
    Test-Path (Join-Path $_.FullName "SKILL.md")
}

$Synced = @()

foreach ($Dir in $SkillDirs) {
    $SkillName = $Dir.Name
    foreach ($TargetRoot in @($HermesUniversalDir, $AgUniversalDir)) {
        $DestDir = Join-Path $TargetRoot $SkillName
        New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
        # Copy/update files inside this universal skill directory without deleting unrelated custom skills
        Copy-Item -Path (Join-Path $Dir.FullName "*") -Destination $DestDir -Recurse -Force
    }
    $Synced += $SkillName
}

$Result = [PSCustomObject]@{
    ok = $true
    synced_count = $Synced.Count
    skills = $Synced
    hermes_target = $HermesUniversalDir
    ag_target = $AgUniversalDir
}

$Result | ConvertTo-Json -Depth 4
