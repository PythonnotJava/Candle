---
name: pkgs
description: "读取 Candle 项目的 SKILL.md，查看包名、SDK 要求、直接依赖、原生库和 MCP 入口。"
metadata:
  format: "1"
  package: "pkgs"
  sdk: ">=0.1.2 <0.2.0"
  dependencies:
    skill_parser: "../../pkgs/skill_parser"
---

# 目录索引

<!-- candle:tree:start -->
```text
pkgs/
├── SKILL.md                           # 应用清单
├── SKILL.md.templ                     # 应用与第三方库共用的语法模板
├── main.candle                        # 读取清单和依赖的示例
├── README.md                          # 字段说明和版本约束
└── candle-grandeur-vitality/
    └── SKILL.md                       # 第三方库清单模板
```
<!-- candle:tree:end -->
