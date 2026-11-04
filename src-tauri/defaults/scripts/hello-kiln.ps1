# Prints the Kiln environment this script runs with (a template for your own scripts)
Write-Output "Hello from Kiln"
Write-Output "KILN_ROOT = $env:KILN_ROOT"
Write-Output "KILN_PHP  = $env:KILN_PHP"
Write-Output "Working directory: $(Get-Location)"
