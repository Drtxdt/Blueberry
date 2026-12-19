"""Shared isolated fixtures for real Unix line editors."""


def fixture(root):
    for name in ["base/bin/python", "base/bin/ros2", "other/bin/python3",
                 "ros/lib/demo_nodes_cpp/talker"]:
        file = root / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("exit 23\n")
        file.chmod(0o755)
    for name in ["base/conda-meta/history", "other/conda-meta/history",
                 "base/lib/python3.10/site-packages/ide_orchid/__main__.py",
                 "base/lib/python3.10/site-packages/pip/__main__.py",
                 "other/lib/python3.10/site-packages/ide_tangerine/__main__.py",
                 "ros/share/ament_index/resource_index/packages/demo_nodes_cpp",
                 "ros/share/ament_index/resource_index/packages/composition",
                 "ros/share/composition/launch/composition_demo.launch.py", "notes.txt"]:
        file = root / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.touch()
    (root / "项目 文件").mkdir()
    index = root/"ros/share/ament_index/resource_index/rosidl_interfaces"
    index.mkdir(parents=True)
    (index/"orchid_msgs").write_text("msg/Flower.idl\nmsg/Flower.msg\nsrv/Bloom.srv\naction/Grow.action\n")


def cases(daily=False):
    tasks = [
        ("py", "python"), ("cond", "conda"), ("ros", "ros2"),
        ("cd ./项", "cd './项目 文件/'"), ("gre", "grep"), ("grep --ig", "grep --ignore-case"),
        ("grep -n 错误 ./no", "grep -n 错误 ./notes.txt"),
        ("python -m pi", "python -m pip"), ("conda activate b", "conda activate base"),
        ("ros2 ru", "ros2 run"), ("ros2 run demo_nodes_cp", "ros2 run demo_nodes_cpp"),
        ("ros2 run demo_nodes_cpp talk", "ros2 run demo_nodes_cpp talker"),
        ("ros2 launch composit", "ros2 launch composition"),
        ("ros2 launch composition comp", "ros2 launch composition composition_demo.launch.py"),
    ]
    if not daily:
        tasks += [
            ("cd ~/项", "cd ~/'项目 文件/'"),
            ("python -m ide_orchi", "python -m ide_orchid"),
            ("ros2 topic ec", "ros2 topic echo"),
            ("ros2 topic echo --on", "ros2 topic echo --once"),
            ("ros2 pkg prefix demo_nodes_c", "ros2 pkg prefix demo_nodes_cpp"),
            ("ros2 interface show orchid_msgs/msg/Fl", "ros2 interface show orchid_msgs/msg/Flower"),
            ("ros2 action send_goal /grow orchid_m", "ros2 action send_goal /grow orchid_msgs/action/Grow"),
            ("ros2 service call /bloom orchid_m", "ros2 service call /bloom orchid_msgs/srv/Bloom"),
        ]
    return tasks
