# Tripwire for the model rule: subagents run on Opus 5.5 (or Fable) at medium effort or higher, both stated on the call.
# PreToolUse hook on the Agent tool. Reads the call as JSON on stdin and denies anything else, with the reason.
$ErrorActionPreference = 'Stop'
try { $call = [Console]::In.ReadToEnd() | ConvertFrom-Json } catch { exit 0 }
$in = $call.tool_input
if ($null -eq $in -or $in.subagent_type -eq 'fork') { exit 0 }  # a fork runs on the parent's model and effort

$why = $null
if (-not $in.model) {
    $why = "Kiln subagents state their model. Pass model: opus (or fable)."
} elseif ($in.model -notmatch '^(opus|fable|claude-opus-5|claude-fable-5)') {
    $why = "Subagents in Kiln run on Opus 5.5 or Fable, not '$($in.model)'. Pass model: opus."
} elseif (-not $in.effort) {
    $why = "Kiln subagents state their effort. Pass effort: medium, high, xhigh or max."
} elseif ($in.effort -eq 'low') {
    $why = "Subagents in Kiln run at medium effort or higher. Pass effort: medium, high, xhigh or max."
}
if ($why) {
    @{ hookSpecificOutput = @{ hookEventName = 'PreToolUse'; permissionDecision = 'deny'; permissionDecisionReason = $why } } |
        ConvertTo-Json -Compress -Depth 4
}
exit 0
