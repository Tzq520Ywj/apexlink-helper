// 品牌白标常量：构建期由 vite.config.ts 从 brand.config.json / example 注入
declare const __BRAND_PRODUCT_NAME__: string;
declare const __BRAND_PRODUCT_NAME_EN__: string;
declare const __BRAND_OFFICIAL_LABEL__: string;
declare const __BRAND_LOGO_MARK__: string;

export const PRODUCT_NAME = __BRAND_PRODUCT_NAME__;
export const PRODUCT_NAME_EN = __BRAND_PRODUCT_NAME_EN__;
export const OFFICIAL_LABEL = __BRAND_OFFICIAL_LABEL__;
export const LOGO_MARK = __BRAND_LOGO_MARK__;
