# Stype 简化配置落地记录

日期：2026-07-04  
目标：ASR 保持新模型链路，LLM 回到旧快模型，再做少量专家包输出预算优化。  
测试对象：`/Applications/Stype.app`

## 最终配置

- ASR：保持 `volcengine`，未改动。
- ASR resourceId：`volc.seedasr.sauc.duration`
- LLM：已从 `doubao-seed-2-0-mini-260428` 切回 `doubao-1-5-lite-32k-250115`
- 默认专家包：恢复为 `builtin.structured`
- 热键：恢复为 `RightOption`
- 场景识别：保持 `off`

## 为什么这么改

这个方案比“三套模型路由”简单，且更贴合当前目标：

- 新 ASR 负责转写准确性和响应速度。
- 旧 LLM 负责专家包整理，延迟明显更低。
- 专家包仍然可用，自动场景和个人错别字词库不需要改链路。

上一轮 A/B 已证明：同一个社交回复专家包，旧 LLM 约 2 秒完成，新 LLM 约 9 秒完成；品牌运营专家包里，新 LLM 会出现 26-31 秒甚至超时回退。

## 本轮实际改动

### 1. 运行态 LLM 模型

Keychain 中只改了一个字段：

```text
providers.llm.ark.model = doubao-1-5-lite-32k-250115
```

没有打印、写入或展示 API Key。

### 2. 专家包输出预算

只降低最容易拖慢的默认输出长度，保留专家包能力：

| 专家包 | 调整前 | 调整后 |
|---|---:|---:|
| `builtin.expert.social_reply` | 4 | 2 |
| `builtin.expert.brand_ops` | 6 | 4 |
| `builtin.expert.web_design` | 7 | 5 |
| `builtin.expert.fashion_art` | 5 | 4 |

未调整：

- `builtin.expert.product_prd` 保持 4
- `builtin.expert.coding_agent` 保持 4

## 验证结果

### 社交回复专家包

- 使用模型：`doubao-1-5-lite-32k-250115`
- 专家包：`builtin.expert.social_reply`
- 输出长度级别：2
- LLM 完成：1839 ms
- 总耗时：2124 ms
- 备注：这条自动化测试被 Finder 抢前台，不能算 TextEdit 插入有效样本；但模型、专家包、输出长度和耗时证据有效。

### 品牌运营专家包

- 使用模型：`doubao-1-5-lite-32k-250115`
- 专家包：`builtin.expert.brand_ops`
- 输出长度级别：4
- 目标 app：TextEdit
- 插入状态：inserted
- 输出字数：约 592 字
- LLM 完成：9336 ms
- 总耗时：9533 ms

对比上一轮：

- 旧配置下品牌运营旧模型输出约 824-869 字，总耗时约 11.6-11.8 秒。
- 新 LLM 下品牌运营曾出现 26.6 秒和 31.2 秒超时回退。
- 当前简化配置后，品牌运营真实 TextEdit 插入约 9.5 秒。

## 回滚点

- LLM 原模型：`doubao-seed-2-0-mini-260428`
- 专家包配置备份：`~/Library/Application Support/OpenLess/style-packs.json.backup-20260704122343-simple-speed-budget`
- 配置切换记录：`~/Desktop/APP/stype-simple-asr2-llm-lite-2026-07-04T12-23-05-920Z/config-switch.json`
- 验证记录：`~/Desktop/APP/stype-simple-config-smoke-2026-07-04T12-24-21-453Z/results.json`

## 后续建议

先用这套简化配置作为主力版本，不急着做复杂多模型路由。

下一步只建议做两个工程优化：

1. 专家包流式预览  
   不直接半截上屏，但在胶囊/浮层先显示生成进度，降低“卡住”的体感。

2. 专家包超时保护  
   12-15 秒未完成时给用户可见提示，并允许保留 raw 或继续等待，避免 30 秒后突然回退。

这两个优化不会改变 ASR、自动场景识别、专家包选择顺序，也不会绕开个人错别字词库。
