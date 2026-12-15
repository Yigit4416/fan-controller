# Only included by the controller on exit. The diagnostic never loads this method.
function Restore-DellProfile {
    $supported = @(for ($i = 0; $i -lt $profiles; ++$i) {
        Read-Resource ($fans + $temps + $other + $i)
    })
    $mode = Read-Thermal 11
    # Never select custom mode, toggle G-mode or guess a default profile.
    if ($null -eq $mode -or $mode -notin 160,161,162,163,164,165 -or $mode -notin $supported) {
        throw 'No supported active Dell profile.'
    }
    $arg = [uint32]($mode * 256 + 1)
    $reply = Invoke-CimMethod -InputObject $device -MethodName Thermal_Control -Arguments @{arg2=$arg} -OperationTimeoutSec 5
    if ($null -eq $reply.argr -or $reply.argr -ne 0) { throw 'Dell rejected profile.' }
    if ((Read-Thermal 11) -ne $mode) { throw 'Profile readback failed.' }
    [Console]::WriteLine("RESTORED $mode")
}
$handoff = $true
$monitor = $true
