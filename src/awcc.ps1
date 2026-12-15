# Embedded by awcc.rs. Only the two Dell query methods are used here.
$ErrorActionPreference = 'Stop'
function Read-Thermal([ValidateSet(2,3,4,5,6,8,9,11,12)][int]$Op, [byte]$Id = 0) {
    $arg = [uint32](($Id * 256) + $Op)
    $reply = Invoke-CimMethod -InputObject $device -MethodName Thermal_Information -Arguments @{arg2=$arg} -OperationTimeoutSec 5
    if ($null -ne $reply.argr -and $reply.argr -ne [uint32]::MaxValue) {
        return $reply.argr
    }
}

function Read-Resource([byte]$Index) {
    $value = Read-Thermal 3 $Index
    if ($null -ne $value) { return ($value -band 255) }
}

function Read-Links([byte]$Fan) {
    $base = $Fan * 256
    $count = (Invoke-CimMethod -InputObject $device -MethodName GetFanSensors -Arguments @{arg2=[uint32]($base + 1)} -OperationTimeoutSec 5).argr
    if ($null -eq $count -or $count -gt 48) { return }
    for ($j = 0; $j -lt $count; ++$j) {
        $arg = [uint32]($j * 65536 + $base + 2)
        $link = (Invoke-CimMethod -InputObject $device -MethodName GetFanSensors -Arguments @{arg2=$arg} -OperationTimeoutSec 5).argr
        if ($null -ne $link -and $link -ne [uint32]::MaxValue) { $link -band 255 }
    }
}

function Read-Optional([int]$Op, [byte]$Id = 0) {
    try {
        $v = Read-Thermal $Op $Id
        if ($null -ne $v) {
            if ($Op -eq 6 -and $v -le 100) { return $v }
            if ($Op -in 5,8,9 -and $v -lt 65535) { return $v }
            if ($Op -eq 11 -and $v -lt 255) { return $v }
            if ($Op -eq 12 -and $v -le 255) { return $v }
        }
    } catch { }
    return '-'
}

try {
    $device = Get-CimInstance -Namespace root\WMI -ClassName AWCCWmiMethodFunction -OperationTimeoutSec 5 | Select-Object -First 1
    if ($null -eq $device) { throw 'Dell AWCC WMI provider not found.' }
    $description = Read-Thermal 2
    if ($null -eq $description) { throw 'System description unavailable.' }
    # Resource counts are four little-endian bytes, in enumeration order.
    $fans, $temps, $other, $profiles = [BitConverter]::GetBytes([uint32]$description)
    if ($fans -gt 16 -or $temps -gt 48 -or $other -gt 48 -or $profiles -gt 32 -or ($temps + $fans) -eq 0) {
        throw "Unexpected Dell resource counts ($fans/$temps/$other/$profiles)."
    }
    if (!$monitor) { "Dell AWCC | $fans fans | $temps sensors | $profiles profiles" }
    $fanIds = @()
    $tempIds = @()
    for ($i = 0; $i -lt ($fans + $temps); ++$i) {
        $id = Read-Resource $i
        if ($null -eq $id -or $id -eq 255) { "Missing resource at index $i"; continue }
        if ($i -lt $fans) { $fanIds += $id } else { $tempIds += $id }
    }
    if (($fanIds.Count + $tempIds.Count) -eq 0) { throw 'No readable resource IDs.' }
    if ($monitor) {
        # Only use the verified G15 layout. Other firmware keeps the SMM path.
        if (($fanIds | Sort-Object) -join ',' -ne '50,51' -or ($tempIds | Sort-Object) -join ',' -ne '1,6') {
            throw 'Unrecognized AWCC layout.'
        }
        if ((@(Read-Links 50) -join ',') -ne '1' -or (@(Read-Links 51) -join ',') -ne '6') {
            throw 'Unexpected AWCC fan associations.'
        }
        if ($handoff) {
            Restore-DellProfile
            exit 0
        }
        $limits = "$(Read-Optional 9 50) $(Read-Optional 9 51)"
        while ([Console]::ReadLine() -eq 'sample') {
            $cpu = Read-Thermal 4 1
            $gpu = Read-Thermal 4 6
            if ($null -eq $cpu) { $cpu = '-' }
            if ($null -eq $gpu) { $gpu = '-' }
            [Console]::WriteLine("DATA $cpu $gpu $(Read-Optional 5 50) $(Read-Optional 5 51) $limits")
        }
        exit 0
    }
    $profileIds = @()
    for ($i = 0; $i -lt $profiles; ++$i) {
        try { $profileIds += Read-Resource ($fans + $temps + $other + $i) } catch { break }
    }
    "Profile IDs: $($profileIds -join ', ') | current: $(Read-Optional 11)"
    foreach ($fan in $fanIds) {
        try { $links = @(Read-Links $fan) } catch { $links = @() }
        $related = if ($links.Count) { $links -join ',' } else { '-' }
        "Fan $fan | sensor IDs: $related | min/max RPM: $(Read-Optional 8 $fan)/$(Read-Optional 9 $fan)"
    }
    for ($n = 1; $n -le $samples; ++$n) {
        if ($n -gt 1) { Start-Sleep -Seconds 2 }
        $values = foreach ($sensor in $tempIds) {
            $value = $null
            try { $value = Read-Thermal 4 $sensor } catch { }
            if ($null -eq $value -or $value -lt 1 -or $value -ge 120) { $value = '-' }
            "${sensor}=$value"
        }
        "TEMPS $n $($values -join ' ')"
        foreach ($fan in $fanIds) {
            "Fan $fan | $(Read-Optional 5 $fan) RPM | $(Read-Optional 6 $fan)% | boost readback (raw): $(Read-Optional 12 $fan)"
        }
    }
} catch {
    if ($_.CategoryInfo.Category -eq 'PermissionDenied' -or $_.Exception.StatusCode -eq 'AccessDenied') {
        'ERROR Windows denied access to Dell AWCC WMI. An administrator terminal may be required.'
    } else {
        "ERROR $($_.Exception.Message -replace '\s+', ' ')"
    }
    exit 1
}
