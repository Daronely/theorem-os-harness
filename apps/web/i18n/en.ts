import admin from './admin.json';
import app from './app.json';
import collaboration from './collaboration.json';
import common from './common.json';
import content from './content.json';
import editor from './editor.json';
import errors from './errors.json';
import explain from './explain.json';
import formalize from './formalize.json';
import guide from './guide.json';
import libraryTrials from './libraryTrials.json';
import login from './login.json';
import modules from './modules.json';
import pages from './pages.json';
import process from './process.json';
import referencePages from './reference-pages.json';
import release from './release.json';
import { server } from './server';

/** English for every Chinese interface string, keyed by the Chinese text. tests/webI18n.test.ts checks coverage. */
export const en: Record<string, string> = {
  ...server,
  ...pages,
  ...common,
  ...app,
  ...collaboration,
  ...modules,
  ...editor,
  ...guide,
  ...referencePages,
  ...admin,
  ...errors,
  ...explain,
  ...formalize,
  ...process,
  ...release,
  ...libraryTrials,
  ...login,
  ...content,
};
