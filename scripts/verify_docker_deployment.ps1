[CmdletBinding()]
param(
    [string]$ProjectRoot,
    [int]$WebPort = 18082,
    [string]$PublicUrl = "",
    [string]$RequiredLlmOrigin = "",
    [string]$TailscaleServiceHost = "",
    [string]$TailscaleServiceName = "",
    [string]$LocalOpsUrl = ""
)

$ErrorActionPreference = "Stop"
if ([string]::IsNullOrWhiteSpace($ProjectRoot)) {
    $ProjectRoot = Split-Path -Parent $PSScriptRoot
}
$ProjectRoot = [System.IO.Path]::GetFullPath($ProjectRoot)
$composePath = Join-Path $ProjectRoot "compose.yml"

& docker compose --project-name bill_analyser --project-directory $ProjectRoot --file $composePath config --quiet
if ($LASTEXITCODE -ne 0) { throw "docker compose config validation failed" }

$required = @(
    "bill-analyser-postgres",
    "bill-analyser-weaviate",
    "bill-analyser-backend",
    "bill-analyser-frontend"
)
$containers = @{}
foreach ($name in $required) {
    $row = @(& docker inspect $name 2>$null | ConvertFrom-Json)[0]
    if ($null -eq $row) { throw "Required container is missing: $name" }
    $health = if ($row.State.Health) { [string]$row.State.Health.Status } else { "none" }
    if (-not $row.State.Running -or $health -ne "healthy") {
        throw "Container is not healthy: $name (running=$($row.State.Running), health=$health)"
    }
    $containers[$name] = [ordered]@{ running = $true; health = $health }
}

$postgresInspect = @(docker inspect "bill-analyser-postgres" | ConvertFrom-Json)[0]
$backendInspect = @(docker inspect "bill-analyser-backend" | ConvertFrom-Json)[0]
$postgresEnvNames = @($postgresInspect.Config.Env | ForEach-Object { ([string]$_ -split "=", 2)[0] })
$backendEnvNames = @($backendInspect.Config.Env | ForEach-Object { ([string]$_ -split "=", 2)[0] })
$backendEnv = @{}
foreach ($entry in $backendInspect.Config.Env) {
    $parts = ([string]$entry -split "=", 2)
    $backendEnv[$parts[0]] = if ($parts.Count -gt 1) { $parts[1] } else { "" }
}
if ($postgresEnvNames -contains "BILL_ANALYSER_AUTH_JWT_SECRET") {
    throw "PostgreSQL container received the application JWT secret"
}
if ($postgresEnvNames -contains "BILL_ANALYSER_OPERATION_PASSWORD") {
    throw "PostgreSQL container received the application operation password"
}
if ($backendEnvNames -contains "POSTGRES_PASSWORD") {
    throw "Backend container received the raw PostgreSQL password variable"
}
if ($postgresEnvNames -notcontains "POSTGRES_PASSWORD" -or $backendEnvNames -notcontains "BILL_ANALYSER_AUTH_JWT_SECRET") {
    throw "Required container-specific runtime variables are missing"
}
if ($backendEnv["BILL_ANALYSER_RUST_OCR_LOCAL_JSON_BUNDLED"] -ne "1") {
    throw "Bundled local OCR capability is not enabled"
}
$llmAllowedOrigins = @([string]$backendEnv["BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST"] -split "[;,]" |
    ForEach-Object { $_.Trim().TrimEnd("/") } |
    Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
$llmOriginCheck = [ordered]@{ configured_count = $llmAllowedOrigins.Count }
if (-not [string]::IsNullOrWhiteSpace($RequiredLlmOrigin)) {
    $normalizedOrigin = $RequiredLlmOrigin.Trim().TrimEnd("/")
    if ($llmAllowedOrigins -notcontains $normalizedOrigin) {
        throw "Required LLM origin is absent from BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST"
    }
    $llmHost = ([System.Uri]$normalizedOrigin).Host
    $llmResolution = & docker exec bill-analyser-backend getent hosts $llmHost
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace(($llmResolution -join ""))) {
        throw "Backend container cannot resolve configured LLM origin host: $llmHost"
    }
    $llmOriginCheck.required_origin_verified = $true
    $llmOriginCheck.dns_resolved = $true
}
$exchangeDnsHosts = @("www.boc.cn", "www.ecb.europa.eu")
foreach ($exchangeDnsHost in $exchangeDnsHosts) {
    $exchangeResolution = & docker exec bill-analyser-backend timeout 10 getent ahostsv4 $exchangeDnsHost
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace(($exchangeResolution -join ""))) {
        throw "Backend container cannot resolve public exchange provider: $exchangeDnsHost"
    }
}
$ocrCheck = & docker exec bill-analyser-backend /opt/bill-analyser-ocr/bin/python /opt/bill-analyser-ocr/rapidocr_adapter.py --check |
    ConvertFrom-Json
if (-not $ocrCheck.ready -or [string]::IsNullOrWhiteSpace([string]$ocrCheck.model)) {
    throw "Bundled local OCR model check failed"
}

$localBase = "http://127.0.0.1:$WebPort"
$localHealth = Invoke-RestMethod -Uri "$localBase/api/health/ready" -TimeoutSec 20
$frontendHealth = Invoke-WebRequest -Uri "$localBase/healthz" -TimeoutSec 10
if ([int]$frontendHealth.StatusCode -ne 200) { throw "Frontend health check failed" }

$result = [ordered]@{
    compose = "valid"
    containers = $containers
    local_ready = [bool]$localHealth
    frontend_status = [int]$frontendHealth.StatusCode
    environment_isolation = "postgres-only database credentials; backend-only application secrets"
    llm_base_url_allowlist = $llmOriginCheck
    bundled_ocr = [ordered]@{ ready = $true; model = [string]$ocrCheck.model }
    public_exchange_dns = $exchangeDnsHosts
}

if (-not [string]::IsNullOrWhiteSpace($TailscaleServiceHost) -and -not [string]::IsNullOrWhiteSpace($TailscaleServiceName)) {
    $serve = & docker exec $TailscaleServiceHost tailscale serve status --json | ConvertFrom-Json
    if ($null -eq $serve.Services.$TailscaleServiceName) { throw "$TailscaleServiceName is absent from Tailscale Serve" }
    $result.tailscale_service = $TailscaleServiceName
}

if (-not [string]::IsNullOrWhiteSpace($PublicUrl)) {
    $publicHost = ([System.Uri]$PublicUrl).Host
    [void](Resolve-DnsName -Name $publicHost -ErrorAction Stop)
    $public = Invoke-WebRequest -Uri $PublicUrl -TimeoutSec 20
    if ([int]$public.StatusCode -ne 200) { throw "Public URL did not return HTTP 200" }
    $result.public_url_status = [int]$public.StatusCode
}

if (-not [string]::IsNullOrWhiteSpace($LocalOpsUrl)) {
    $credentialPath = Join-Path $env:LOCALAPPDATA "LocalOps\control-credential.json"
    $credential = Get-Content -LiteralPath $credentialPath -Raw | ConvertFrom-Json
    $headers = @{ Authorization = "Bearer $($credential.token)" }
    $state = Invoke-RestMethod -Uri "$LocalOpsUrl/api/state" -Headers $headers -TimeoutSec 15
    $app = @($state.apps | Where-Object {
        $_.dockerResource -and $_.dockerResource.kind -eq "compose" -and $_.dockerResource.projectName -eq "bill_analyser"
    }) | Select-Object -First 1
    if ($null -eq $app) { throw "LocalOps does not contain the bill_analyser Compose resource" }
    $result.local_ops_app = [ordered]@{ id = $app.id; name = $app.name; running = $app.running }
}

$result | ConvertTo-Json -Depth 8
