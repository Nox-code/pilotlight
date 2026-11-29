# Prints the Pilotlight environment this script runs with (a template for your own scripts)
Write-Output "Hello from Pilotlight"
Write-Output "PILOTLIGHT_ROOT = $env:PILOTLIGHT_ROOT"
Write-Output "PILOTLIGHT_PHP  = $env:PILOTLIGHT_PHP"
Write-Output "Working directory: $(Get-Location)"
