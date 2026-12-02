import { h, render } from 'preact';
import { CommunityBoard } from './CommunityBoard';
import { locale, otherLocale } from '../i18n';

const explicit = new URLSearchParams(location.search).get('lang');
const language = explicit === 'zh' || explicit === 'en' ? explicit : locale;
const tx = (zh: string, en: string) => (language === 'en' ? en : zh);
document.documentElement.lang = language === 'en' ? 'en' : 'zh-CN';
document.title = tx('社区开放解题 · TheoremOS', 'Community open problems · TheoremOS');
const root = document.getElementById('community-root');
if (root) render(h(CommunityBoard, { language }), root);
const home = document.querySelector<HTMLAnchorElement>('[data-community-home]');
if (home) {
  home.textContent = tx('打开工作台', 'Open the workbench');
  home.href = `./?lang=${language}`;
}
const languageLink = document.querySelector<HTMLAnchorElement>('[data-community-language]');
if (languageLink) {
  languageLink.textContent = otherLocale.label;
  languageLink.href = `community.html?lang=${otherLocale.locale}${location.hash}`;
}
const skip = document.querySelector<HTMLAnchorElement>('.skip-link');
if (skip) skip.textContent = tx('跳到主要内容', 'Skip to main content');
