$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

function Get-MenuPackage([string] $name) {
    Get-AppxPackage -Name $name | Where-Object {
        $_.Name -eq $name -and $_.Publisher -eq 'CN=ExtraIconFolder'
    }
}

function Remove-MenuPackage([string] $name) {
    foreach ($package in @(Get-MenuPackage $name)) {
        Remove-AppxPackage -Package $package.PackageFullName
    }
    if (Get-MenuPackage $name) {
        throw ('Windows still lists the package ' + $name)
    }
}

function Get-MenuState {
    if (Get-MenuPackage $oldName) { return 'old' }
    $packages = @(Get-MenuPackage $menuName)
    if ($packages.Count -eq 0) { return 'off' }
    if ($packages.Count -eq 1 -and [string] $packages[0].Status -eq 'Ok') { return 'on' }
    return 'repair'
}

$menuName = 'drphe.ExtraIconFolder.Explorer'
$oldName = 'drphe.ExtraIconFolder.Menu'

try {
    $action = $env:EXTRA_ICON_FOLDER_MENU_ACTION
    switch ($action) {
        'status' {
            Get-MenuState
        }
        'prune' {
            Remove-MenuPackage $oldName
        }
        'remove' {
            Remove-MenuPackage $menuName
            Remove-MenuPackage $oldName
            Get-MenuState
        }
        { $_ -in 'enable', 'repair' } {
            $certificatePath = Join-Path $env:EXTRA_ICON_FOLDER_INSTALL 'ExtraIconFolder.Menu.cer'
            $packagePath = Join-Path $env:EXTRA_ICON_FOLDER_INSTALL 'ExtraIconFolder.Menu.msix'
            if (!(Test-Path -LiteralPath $packagePath -PathType Leaf) -or
                !(Test-Path -LiteralPath $certificatePath -PathType Leaf)) {
                throw 'Missing bundled menu package or certificate.'
            }
            $certificate = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new($certificatePath)
            $storePath = 'Cert:\LocalMachine\TrustedPeople\' + $certificate.Thumbprint
            if (!(Test-Path -LiteralPath $storePath)) {
                throw 'EXTRA_ICON_FOLDER_CERT_NOT_TRUSTED'
            }
            Remove-MenuPackage $oldName
            if ($action -eq 'repair') { Remove-MenuPackage $menuName }
            Add-AppxPackage -Path $packagePath -ForceApplicationShutdown
            Get-MenuState
        }
        default { throw 'Unknown Explorer menu action.' }
    }
} catch {
    [Console]::Error.WriteLine($_.ToString())
    [Console]::Error.WriteLine($_.FullyQualifiedErrorId)
    exit 1
}
