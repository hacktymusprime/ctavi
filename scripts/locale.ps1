param([string]$CtaviKey)

function Get-CtaviLanguage([string]$Language, [string]$SettingsFile) {
    foreach ($tag in $Language, $env:CTAVI_MENU_LANGUAGE) {
        if ($tag -and $tag.Trim()) { return $tag.Trim() }
    }

    $homeDir = if ($env:CTAVI_HOME) { $env:CTAVI_HOME } else { Join-Path $env:LOCALAPPDATA 'ctavi' }
    foreach ($file in $SettingsFile, (Join-Path $homeDir 'ctavi-settings.txt')) {
        if (!$file -or !(Test-Path -LiteralPath $file -PathType Leaf)) { continue }
        $saved = $null
        foreach ($line in Get-Content -LiteralPath $file -Encoding UTF8 -ErrorAction SilentlyContinue) {
            if ($line -match '^\s*CTAVI_MENU_LANGUAGE\s*=(.*)$') { $saved = $Matches[1].Trim() }
        }
        if ($saved) { return $saved }
    }

    'auto'
}

function Read-CtaviCatalog([string]$Path) {
    try {
        $json = Get-Content -LiteralPath $Path -Raw -Encoding UTF8 -ErrorAction Stop
        ConvertFrom-Json -InputObject $json -ErrorAction Stop
    }
    catch { }
}

function Get-CtaviMessages([string]$Language) {
    if ($Language -in 'auto', 'system') { $Language = [Globalization.CultureInfo]::CurrentUICulture.Name }
    $tag = ($Language.Trim() -split '[.@]', 2)[0].Replace('_', '-')
    $dir = Join-Path (Split-Path $PSScriptRoot -Parent) 'locales'
    $english = Read-CtaviCatalog (Join-Path $dir 'en.json')
    $selected = $null
    if ($tag -and $tag -ne 'en') {
        $catalogs = @($english)
        $catalogs += @(Get-ChildItem -LiteralPath $dir -Filter '*.json' -File -ErrorAction SilentlyContinue |
            Where-Object Name -ne 'en.json' | Sort-Object Name |
            ForEach-Object { Read-CtaviCatalog $_.FullName })
        while ($tag) {
            $selected = $catalogs | Where-Object { $_.tag -eq $tag } | Select-Object -First 1
            if (!$selected) { $selected = $catalogs | Where-Object { $tag -in $_.aliases } | Select-Object -First 1 }
            if ($selected -or !$tag.Contains('-')) { break }
            $tag = $tag.Substring(0, $tag.LastIndexOf('-'))
        }
    }
    $messages = @{}
    foreach ($catalog in $english, $selected) {
        foreach ($entry in $catalog.messages.PSObject.Properties) {
            $messages[$entry.Name] = $entry.Value
        }
    }
    return $messages
}

function Get-CtaviText([string]$Key) {
    if ($ctaviMessages -and $ctaviMessages.ContainsKey($Key)) { return $ctaviMessages[$Key] }
    $Key
}

if ($CtaviKey) {
    $ctaviMessages = Get-CtaviMessages (Get-CtaviLanguage)
    [Console]::Error.WriteLine((Get-CtaviText $CtaviKey))
}
