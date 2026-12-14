//! Additional offline workflows. Only the checked-in tokens are syntax.
//! All supplied values are rendered as individual, shell-quoted arguments.

pub struct Preset {
    pub id: &'static str,
    pub terms: &'static [&'static str],
    pub tokens: &'static [&'static str],
    pub description: &'static str,
    pub field: Option<Field>,
}

#[derive(Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: &'static str,
    pub source: &'static str,
    pub flag: &'static str,
    pub required: bool,
}

const FILE: Field = Field {
    name: "path",
    label: "文件路径",
    kind: "file",
    source: "",
    flag: "",
    required: true,
};
const DIR: Field = Field {
    name: "path",
    label: "目录",
    kind: "directory",
    source: "",
    flag: "",
    required: true,
};
const PSDIR: Field = Field {
    name: "path",
    label: "起始目录",
    kind: "directory",
    source: "",
    flag: "-LiteralPath",
    required: true,
};
const CARGO: Field = Field {
    name: "package",
    label: "工作区包",
    kind: "dynamic",
    source: "cargo.packages",
    flag: "-p",
    required: true,
};
const TESTS: Field = Field {
    name: "path",
    label: "测试文件",
    kind: "dynamic",
    source: "python.tests",
    flag: "",
    required: true,
};
const NAME: Field = Field {
    name: "name",
    label: "名称",
    kind: "text",
    source: "",
    flag: "",
    required: true,
};
const PACKAGE: Field = Field {
    name: "package",
    label: "包名",
    kind: "text",
    source: "",
    flag: "",
    required: true,
};
const REVISION: Field = Field {
    name: "revision",
    label: "分支或引用",
    kind: "dynamic",
    source: "git.refs",
    flag: "",
    required: true,
};
pub const PRESETS: &[Preset] = &[
    Preset {
        id: "git-undo",
        terms: &[
            "撤销上一次提交但保留修改",
            "cxsyctjdblxg",
            "chexiaoshangyicitijiaodanbaoliuxiugai",
            "undo last commit",
            "撤销上次提交",
            "撤回上次提交",
            "cxsctj",
        ],
        tokens: &["git", "reset", "--soft", "HEAD~1"],
        description: "将当前分支移回上一提交，保留暂存区与工作区。只适合尚未共享且有父提交的普通提交",
        field: None,
    },
    Preset {
        id: "git-status",
        terms: &[
            "查看工作区状态",
            "ckgzqzt",
            "chakangongzuoquzhuangtai",
            "working tree status",
        ],
        tokens: &["git", "status", "--short", "--branch"],
        description: "显示分支、暂存和未跟踪文件",
        field: None,
    },
    Preset {
        id: "git-staged",
        terms: &[
            "查看已暂存改动",
            "ckyzcgd",
            "chakanyizancungaidong",
            "staged changes",
        ],
        tokens: &["git", "diff", "--cached", "--", "{path}"],
        description: "显示即将提交的差异，留空时查看所有文件",
        field: Some(Field {
            required: false,
            ..FILE
        }),
    },
    Preset {
        id: "git-stage",
        terms: &[
            "暂存指定文件",
            "zczdwj",
            "zancunzhidingwenjian",
            "stage file",
        ],
        tokens: &["git", "add", "--", "{path}"],
        description: "把所选文件的当前内容加入暂存区",
        field: Some(FILE),
    },
    Preset {
        id: "git-unstage",
        terms: &[
            "取消文件暂存",
            "qxwjzc",
            "quxiaowenjianzancun",
            "unstage file",
        ],
        tokens: &["git", "restore", "--staged", "--", "{path}"],
        description: "从暂存区撤回所选文件，保留工作区内容",
        field: Some(FILE),
    },
    Preset {
        id: "git-blame",
        terms: &[
            "查看文件行历史",
            "ckwjhls",
            "chakanwenjianhanglishi",
            "line history",
        ],
        tokens: &["git", "blame", "--", "{path}"],
        description: "逐行查看最后一次修改的提交和作者",
        field: Some(FILE),
    },
    Preset {
        id: "git-show",
        terms: &[
            "查看提交详情",
            "cktjxq",
            "chakantijiaoxiangqing",
            "show commit",
        ],
        tokens: &["git", "show", "{revision}"],
        description: "显示提交元数据和差异，留空时查看 HEAD",
        field: Some(Field {
            required: false,
            ..REVISION
        }),
    },
    Preset {
        id: "git-fetch",
        terms: &[
            "更新远端引用",
            "gxydyy",
            "gengxinyuanduanyinyong",
            "fetch remotes",
        ],
        tokens: &["git", "fetch", "--all"],
        description: "执行时连接已配置的远端并更新引用，不合并到工作分支",
        field: None,
    },
    Preset {
        id: "git-graph",
        terms: &["查看分支图", "ckfzt", "chakanfenzhitu", "branch graph"],
        tokens: &["git", "log", "--graph", "--oneline", "--decorate", "--all"],
        description: "以图形方式显示本地引用的提交关系",
        field: None,
    },
    Preset {
        id: "git-stash-list",
        terms: &["查看暂存栈", "ckzcz", "chakanzancunzhan", "list stashes"],
        tokens: &["git", "stash", "list"],
        description: "列出保存的工作区快照",
        field: None,
    },
    Preset {
        id: "cargo-check",
        terms: &["检查编译错误", "jcbycw", "jianchabianyicuowu", "check rust"],
        tokens: &["cargo", "check", "{package}"],
        description: "检查工作区或指定包的类型错误，可运行构建脚本",
        field: Some(Field {
            required: false,
            ..CARGO
        }),
    },
    Preset {
        id: "cargo-clippy",
        terms: &[
            "检查代码质量",
            "jcdmzl",
            "jianchadaimazhiliang",
            "lint rust",
        ],
        tokens: &["cargo", "clippy", "{package}"],
        description: "用 Clippy 检查常见问题，可运行项目构建脚本",
        field: Some(Field {
            required: false,
            ..CARGO
        }),
    },
    Preset {
        id: "cargo-format",
        terms: &[
            "检查代码格式",
            "jcdmgs",
            "jianchadaimageshi",
            "check formatting",
        ],
        tokens: &["cargo", "fmt", "--all", "--", "--check"],
        description: "检查整个工作区的格式并展示差异，不改写文件",
        field: None,
    },
    Preset {
        id: "cargo-doc",
        terms: &[
            "生成项目文档",
            "scxmwd",
            "shengchengxiangmuwendang",
            "build rust docs",
        ],
        tokens: &["cargo", "doc", "--no-deps", "{package}"],
        description: "生成本地文档，省略依赖库文档",
        field: Some(Field {
            required: false,
            ..CARGO
        }),
    },
    Preset {
        id: "cargo-tree",
        terms: &["查看依赖树", "ckyls", "chakanyilaishu", "dependency tree"],
        tokens: &["cargo", "tree", "{package}"],
        description: "列出指定包或整个项目的依赖关系",
        field: Some(Field {
            required: false,
            ..CARGO
        }),
    },
    Preset {
        id: "cargo-release",
        terms: &[
            "构建发布版本",
            "gjfbbb",
            "goujianfabubanben",
            "release build",
        ],
        tokens: &["cargo", "build", "--release", "{package}"],
        description: "启用 Release 优化，编译项目或指定包",
        field: Some(Field {
            required: false,
            ..CARGO
        }),
    },
    Preset {
        id: "npm-scripts",
        terms: &[
            "列出项目脚本",
            "lcxmjb",
            "liechuxiangmujiaoben",
            "list scripts",
        ],
        tokens: &["npm", "run"],
        description: "列出当前项目可用脚本，不指定脚本名称",
        field: None,
    },
    Preset {
        id: "npm-deps",
        terms: &[
            "查看直接依赖",
            "ckzjyl",
            "chakanzhijieyilai",
            "list dependencies",
        ],
        tokens: &["npm", "ls", "--depth=0"],
        description: "显示项目顶层已安装的包",
        field: None,
    },
    Preset {
        id: "npm-why",
        terms: &[
            "解释依赖来源",
            "jsylly",
            "jieshiyilailaiyuan",
            "explain package",
        ],
        tokens: &["npm", "explain", "{package}"],
        description: "解释指定依赖为何出现在项目中",
        field: Some(PACKAGE),
    },
    Preset {
        id: "npm-outdated",
        terms: &[
            "检查过期依赖",
            "jcgqyl",
            "jianchaguoqiyilai",
            "outdated packages",
        ],
        tokens: &["npm", "outdated"],
        description: "执行时查询注册表并对比可更新版本",
        field: None,
    },
    Preset {
        id: "npm-test",
        terms: &[
            "运行项目测试",
            "yxxmcs",
            "yunxingxiangmuceshi",
            "run npm test",
        ],
        tokens: &["npm", "test"],
        description: "执行项目声明的 test 及相关生命周期脚本",
        field: None,
    },
    Preset {
        id: "node-check",
        terms: &[
            "检查脚本语法",
            "jcjbyf",
            "jianchajiaobenyufa",
            "check javascript",
        ],
        tokens: &["node", "--check", "{path}"],
        description: "仅检查 JavaScript 语法，不运行脚本主体",
        field: Some(FILE),
    },
    Preset {
        id: "python-venv",
        terms: &[
            "创建标准虚拟环境",
            "cjbzxnhj",
            "chuangjianbiaozhunxunihuanjing",
            "create python venv",
        ],
        tokens: &["python", "-m", "venv", "{path}"],
        description: "在指定目录创建 Python 虚拟环境，例如 .venv",
        field: Some(DIR),
    },
    Preset {
        id: "python-pip-list",
        terms: &[
            "查看已安装包",
            "ckyazb",
            "chakanyianzhuangbao",
            "list python packages",
        ],
        tokens: &["python", "-m", "pip", "list"],
        description: "显示当前解释器环境中的 Python 包",
        field: None,
    },
    Preset {
        id: "python-pip-show",
        terms: &[
            "查看包信息",
            "ckbxx",
            "chakanbaoxinxi",
            "show python package",
        ],
        tokens: &["python", "-m", "pip", "show", "{package}"],
        description: "查看版本、安装位置和依赖",
        field: Some(PACKAGE),
    },
    Preset {
        id: "python-pip-check",
        terms: &[
            "检查依赖冲突",
            "jcylct",
            "jianchayilaichongtu",
            "check python dependencies",
        ],
        tokens: &["python", "-m", "pip", "check"],
        description: "检查当前环境的依赖完整性和版本冲突",
        field: None,
    },
    Preset {
        id: "python-test",
        terms: &[
            "运行指定测试",
            "yxzdcs",
            "yunxingzhidingceshi",
            "run pytest",
        ],
        tokens: &["python", "-m", "pytest", "{path}"],
        description: "通过当前解释器运行测试，执行时会加载项目代码",
        field: Some(Field {
            required: false,
            ..TESTS
        }),
    },
    Preset {
        id: "python-freeze",
        terms: &[
            "导出依赖清单",
            "dcylqd",
            "daochuyilaiqingdan",
            "freeze python packages",
        ],
        tokens: &["python", "-m", "pip", "freeze"],
        description: "将当前环境的依赖版本打印到终端",
        field: None,
    },
    Preset {
        id: "ps-location",
        terms: &["切换目录", "qhml", "qiehuanmulu", "change directory"],
        tokens: &["Set-Location", "-LiteralPath", "{path}"],
        description: "切换当前 PowerShell 目录，保留方括号等特殊字符",
        field: Some(DIR),
    },
    Preset {
        id: "ps-tail",
        terms: &["查看日志末尾", "ckrzmw", "chakanrizhimowei", "tail file"],
        tokens: &["Get-Content", "-Tail", "50", "-LiteralPath", "{path}"],
        description: "读取指定文件的最后 50 行",
        field: Some(FILE),
    },
    Preset {
        id: "ps-hash",
        terms: &["计算文件哈希", "jswjhx", "jisuanwenjianhaxi", "hash file"],
        tokens: &[
            "Get-FileHash",
            "-Algorithm",
            "SHA256",
            "-LiteralPath",
            "{path}",
        ],
        description: "计算文件的 SHA-256 摘要",
        field: Some(FILE),
    },
    Preset {
        id: "ps-open",
        terms: &["读取文件内容", "dqwjnr", "duquwenjianneirong", "read file"],
        tokens: &["Get-Content", "-Raw", "-LiteralPath", "{path}"],
        description: "以完整字符串读取文件内容",
        field: Some(FILE),
    },
    Preset {
        id: "ps-where",
        terms: &[
            "查找命令位置",
            "czmlwz",
            "chazhaominglingweizhi",
            "find executable",
        ],
        tokens: &["Get-Command", "-All", "-Name", "{name}"],
        description: "查看同名命令、别名与可执行文件的解析顺序",
        field: Some(NAME),
    },
    Preset {
        id: "ps-files",
        terms: &[
            "列出隐藏文件",
            "lcycwj",
            "liechuyincangwenjian",
            "list hidden files",
        ],
        tokens: &["Get-ChildItem", "-Force", "-Hidden", "{path}"],
        description: "查看隐藏项目，留空时使用当前目录",
        field: Some(Field {
            required: false,
            ..PSDIR
        }),
    },
    Preset {
        id: "ps-children",
        terms: &[
            "查看目录内容",
            "ckmlnr",
            "chakanmuluneirong",
            "list directory",
        ],
        tokens: &["Get-ChildItem", "{path}"],
        description: "按字面路径列出子项目，留空时使用当前目录",
        field: Some(Field {
            required: false,
            ..PSDIR
        }),
    },
    Preset {
        id: "ps-process",
        terms: &["查找进程", "czjc", "chazhaojincheng", "find process"],
        tokens: &["Get-Process", "-Name", "{name}"],
        description: "按进程名筛选本机进程，支持通配符",
        field: Some(NAME),
    },
];
