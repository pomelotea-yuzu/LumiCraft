# luts/ · LUT 落点

- `.cube` 等自用 LUT 及其辅助图、图集、缓存只在本机使用。用应用的本地入口导入，不存入 Git，也不随对外安装包分发。
- 本目录不作为应用启动必需的资源库，也不放第三方产品的 LUT、配置或素材。合成 LUT 的生成代码与独立期望值放 [`fixtures/`](../../fixtures/README.md)；本机生成的中间产物放 [`artifacts/`](../../artifacts/README.md)。
