import { admin } from './admin';
import { app } from './app';
import { collaboration } from './collaboration';
import { common } from './common';
import content from './content.json';
import { editor } from './editor';
import errors from './errors.json';
import { explain } from './explain';
import { formalize } from './formalize';
import { guide } from './guide';
import libraryTrials from './libraryTrials.json';
import login from './login.json';
import { modules } from './modules';
import { pages } from './pages';
import { process } from './process';
import referencePages from './reference-pages.json';
import { release } from './release';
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
