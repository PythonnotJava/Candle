---
name: candle-grandeur-vitality
description: "在 Grandeur 应用中嵌入 Vitality 动画。需要实时预览、时间轴、参数检查器或后台导出 MP4 时使用。"
compatibility: "Windows x64，音视频功能使用 Windows Media Foundation。"
# license: "MIT"  # 按项目实际授权填写
metadata:
  format: "1"
  package: "grandeur_vitality"
  sdk: ">=0.1.2 <0.2.0"
  target:
    - windows
  dependencies:
    grandeur: ^0.1.0
    vitality: ^0.1.0
  native:
    windows-x64: "bin/grandeur_vitality.lib"
---

# 目录索引

<!-- candle:tree:start -->
```text
grandeur_vitality/
├── SKILL.md
├── README.md
├── lib/
│   ├── grandeur_vitality.candle        # 公共导出入口
│   ├── controller.candle               # 播放状态与时间控制
│   ├── view.candle                     # 预览和像素取色
│   ├── player.candle                   # 播放器控件
│   ├── timeline.candle                 # 时间轴和关键帧
│   ├── inspector.candle                # 参数编辑和性能指标
│   ├── exporter.candle                 # 异步视频导出
│   ├── ui.candle                       # 控件绘制辅助函数
│   └── native.candle                   # 原生函数声明
├── native/
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs                      # 预览线程
│       └── export.rs                   # 导出队列
├── examples/
│   ├── minimal.candle                  # 从最小预览开始
│   ├── orbit.candle                    # 行星动画场景
│   └── studio.candle                   # 完整编辑器
├── tests/
├── build.ps1
└── test.ps1
```
<!-- candle:tree:end -->
