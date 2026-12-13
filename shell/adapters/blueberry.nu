# External completion in a Nushell session.
$env.config.completions.external.enable = true
$env.config.completions.external.completer = {|place|
    let args = if (($place | describe) | str starts-with "record") { $place.command } else { $place }
    let bin = ($env.BLUEBERRY_BIN? | default "blueberry")
    let result = ($args | str join " " | ^$bin complete --shell nu --stdin --words | lines)
    if ($result | is-empty) { null } else { $result }
}
