#!/usr/bin/env bash
# Linux x86_64. Run the same executable in pinned ROS core images. Fetching
# images is a separate step from the network-isolated ROS discovery test.
set -euo pipefail
interfaces=
if [[ $# == 3 && $2 == --with-examples && $3 =~ ^(humble|jazzy|lyrical)$ ]]; then
    interfaces=$3
elif [[ $# != 1 ]]; then
    echo 'Usage: test-ros2-matrix.sh EXE [--with-examples humble|jazzy|lyrical]' >&2
    exit 2
fi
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
    mounts=()
    options=()
    if [[ -n $interfaces && $image == "ros:$interfaces-"* ]]; then
        # The core images lack example action definitions. Use only the
        # matching, installed system package, never a workspace or overlay.
        package="ros-$interfaces-example-interfaces"
        root="/opt/ros/$interfaces"
        dpkg-query -W "$package"
        changed=$(dpkg --verify "$package")
        [[ -z $changed ]] || { echo "Modified $package" >&2; exit 1; }
        while IFS= read -r path; do
            case "$path" in
                "$root"/lib/libexample_interfaces__*.so | \
                "$root"/*/python3.*/*-packages/example_interfaces | \
                "$root"/share/ament_index/resource_index/packages/example_interfaces | \
                "$root"/share/example_interfaces) ;;
                *) continue ;;
            esac
            [[ -e $path && $(realpath "$path") == "$path" ]]
            mounts+=(--mount "type=bind,source=$path,target=$path,readonly")
        done < <(dpkg-query -L "$package")
        options+=(--require-action)
    fi
    if ! docker image inspect "$image" >/dev/null 2>&1; then
        docker pull "$image"
    fi
    docker run --rm --pull never --network none --cap-drop ALL \
        --security-opt no-new-privileges --user 1000:1000 --env HOME=/tmp \
        --mount "type=bind,source=$tests,target=/tests,readonly" \
        --mount "type=bind,source=$exe,target=/blueberry,readonly" \
        "${mounts[@]}" \
        --workdir /tmp "$image" timeout 80 /usr/bin/python3 -B \
        /tests/test-ros2-graph.py /blueberry "${options[@]}" || status=1
done
exit "$status"
