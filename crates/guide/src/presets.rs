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
const PROJECT_VALUE: Field = Field {
    kind: "dynamic",
    ..NAME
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
    Preset {
        id: "git-file-log",
        terms: &[
            "查看文件改名历史",
            "ckwjgmls",
            "chakanwenjiangaiminglishi",
            "file history",
        ],
        tokens: &["git", "log", "--follow", "--oneline", "--", "{path}"],
        description: "按重命名前后的文件路径追踪提交",
        field: Some(FILE),
    },
    Preset {
        id: "git-branch-contains",
        terms: &[
            "查找包含提交的分支",
            "czbhtjdfz",
            "chazhaobaohantijiaodefenzhi",
            "branches containing commit",
        ],
        tokens: &["git", "branch", "--contains", "{revision}"],
        description: "列出包含指定提交的本地分支",
        field: Some(REVISION),
    },
    Preset {
        id: "git-diff-stat",
        terms: &[
            "查看改动统计",
            "ckgdtj",
            "chakangaidongtongji",
            "diff statistics",
        ],
        tokens: &["git", "diff", "--stat", "{revision}"],
        description: "按文件汇总增加和删除的行数，留空比较工作区与暂存区",
        field: Some(Field {
            required: false,
            ..REVISION
        }),
    },
    Preset {
        id: "cargo-bin",
        terms: &[
            "运行二进制目标",
            "yxejzmb",
            "yunxingerjinzhimubiao",
            "cargo run bin",
        ],
        tokens: &["cargo", "run", "--bin", "{bin}"],
        description: "选择 Cargo 项目里的可执行目标",
        field: Some(Field {
            name: "bin",
            label: "可执行目标",
            source: "cargo.bins",
            ..PROJECT_VALUE
        }),
    },
    Preset {
        id: "cargo-example",
        terms: &[
            "运行示例程序",
            "yxslcx",
            "yunxingshilichengxu",
            "cargo run example",
        ],
        tokens: &["cargo", "run", "--example", "{example}"],
        description: "从 Cargo 示例目标中选择程序",
        field: Some(Field {
            name: "example",
            label: "示例名称",
            source: "cargo.examples",
            ..PROJECT_VALUE
        }),
    },
    Preset {
        id: "npm-version",
        terms: &["查询包版本", "cxbbb", "chaxunbaobanben", "npm view version"],
        tokens: &["npm", "view", "{package}", "version"],
        description: "执行后从 npm 注册表查询包版本",
        field: Some(PACKAGE),
    },
    Preset {
        id: "pnpm-why",
        terms: &["追踪依赖来源", "zzylly", "zhuizongyilailaiyuan", "pnpm why"],
        tokens: &["pnpm", "why", "{package}"],
        description: "查看哪些工作区依赖了指定的包",
        field: Some(PACKAGE),
    },
    Preset {
        id: "node-test",
        terms: &[
            "运行 Node 测试",
            "yxnodecs",
            "yunxingnodeceshi",
            "node test",
        ],
        tokens: &["node", "--test", "{path}"],
        description: "用 Node.js 内置测试运行器运行一个文件",
        field: Some(Field {
            label: "测试文件",
            ..FILE
        }),
    },
    Preset {
        id: "python-json",
        terms: &["格式化 JSON 文件", "gshjson", "geshihuajson", "format json"],
        tokens: &["python", "-m", "json.tool", "{path}"],
        description: "验证文件并在终端打印格式化结果，保留原文件",
        field: Some(FILE),
    },
    Preset {
        id: "python-select-test",
        terms: &[
            "筛选测试用例",
            "sxcsyl",
            "shaixuanceshiyongli",
            "pytest filter",
        ],
        tokens: &["python", "-m", "pytest", "-k", "{filter}"],
        description: "按名称表达式筛选 pytest 用例",
        field: Some(Field {
            name: "filter",
            label: "名称表达式",
            ..NAME
        }),
    },
    Preset {
        id: "ruff-check",
        terms: &[
            "检查 Python 代码",
            "jcpydm",
            "jianchapythondaima",
            "ruff check",
        ],
        tokens: &["ruff", "check", "{path}"],
        description: "使用 Ruff 检查指定目录，留空检查当前项目",
        field: Some(Field {
            required: false,
            ..DIR
        }),
    },
    Preset {
        id: "ruff-format",
        terms: &[
            "检查 Python 格式",
            "jcpygs",
            "jianchapythongeshi",
            "ruff format check",
        ],
        tokens: &["ruff", "format", "--check", "{path}"],
        description: "检查格式并保留原文件，留空检查当前项目",
        field: Some(Field {
            required: false,
            ..DIR
        }),
    },
    Preset {
        id: "ps-exists",
        terms: &[
            "检查路径是否存在",
            "jcljsfcz",
            "jianchalujingshifoucunzai",
            "test path",
        ],
        tokens: &["Test-Path", "-LiteralPath", "{path}"],
        description: "按字面路径检查项目是否存在",
        field: Some(FILE),
    },
    Preset {
        id: "code-open",
        terms: &["打开项目目录", "dkxmml", "dakaixiangmumulu", "open project"],
        tokens: &["code", "--reuse-window", "{path}"],
        description: "在已有 VS Code 窗口中打开所选目录",
        field: Some(DIR),
    },
    Preset {
        id: "dotnet-test",
        terms: &[
            "运行 dotnet 测试",
            "yxdncs",
            "yunxingdotnetceshi",
            "dotnet test",
        ],
        tokens: &["dotnet", "test", "{project}"],
        description: "选择本地项目运行测试",
        field: Some(Field {
            name: "project",
            label: "项目文件",
            source: "dotnet.projects",
            ..PROJECT_VALUE
        }),
    },
    Preset {
        id: "go-test",
        terms: &["运行 Go 测试", "yxgocs", "yunxinggoceshi", "go test"],
        tokens: &["go", "test", "./..."],
        description: "运行当前模块下所有包的测试",
        field: None,
    },
    Preset {
        id: "conda-activate",
        terms: &[
            "进入 Conda 环境",
            "jrcondahj",
            "jinrucondahuanjing",
            "conda activate",
        ],
        tokens: &["conda", "activate", "{env}"],
        description: "选择本机 Conda 环境",
        field: Some(Field {
            name: "env",
            label: "环境名称",
            source: "conda.environments",
            ..PROJECT_VALUE
        }),
    },
    Preset {
        id: "kube-logs",
        terms: &[
            "查看 Kubernetes 日志",
            "ckk8srz",
            "chakankubernetesrizhi",
            "kubectl logs",
        ],
        tokens: &["kubectl", "logs", "{pod}"],
        description: "手动输入 Pod 名称，执行后读取日志",
        field: Some(Field {
            name: "pod",
            label: "Pod 名称",
            ..NAME
        }),
    },
    Preset {
        id: "ssh-connect",
        terms: &["连接 SSH 主机", "ljsshzj", "lianjiesshzhuji", "ssh host"],
        tokens: &["ssh", "{host}"],
        description: "选择本地 SSH 配置中的主机别名",
        field: Some(Field {
            name: "host",
            label: "主机别名",
            source: "ssh.hosts",
            ..PROJECT_VALUE
        }),
    },
];
