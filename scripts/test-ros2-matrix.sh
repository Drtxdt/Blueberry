#!/usr/bin/env bash
# Linux x86_64. Run the same executable in pinned ROS core images. Fetching
# images is a separate step from the network-isolated ROS discovery test.
set -euo pipefail
exe=$(realpath "$1")
tests=$(cd -- "$(dirname -- "$0")" && pwd -P)
test -x "$exe"
images=(
    ros:humble-ros-core-jammy@sha256:aac2b4215b5564fefc86da71cddfb2bb1486804777e0a532f2fec93a2978c0d6
    ros:jazzy-ros-core@sha256:4fe69270d4363c634d1a327663c2e331c23caf13adcb90025cf8ab95e4cbeed4
    ros:lyrical-ros-core-resolute@sha256:db1376a2739e7a7b40434c38e57398842c10f7a4d88b3098ea5ac879d592b436
)
status=0
for image in "${images[@]}"; do
    echo "$image"
    if ! docker image inspect "$image" >/dev/null 2>&1; then
        docker pull "$image"
    fi
    docker run --rm --pull never --network none --cap-drop ALL \
        --security-opt no-new-privileges --user 1000:1000 --env HOME=/tmp \
        --mount "type=bind,source=$tests,target=/tests,readonly" \
        --mount "type=bind,source=$exe,target=/blueberry,readonly" \
        --workdir /tmp "$image" timeout 80 /usr/bin/python3 -B \
        /tests/test-ros2-graph.py /blueberry || status=1
done
exit "$status"
