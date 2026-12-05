import { createElement, render } from 'preact';
import { ResearchApp } from './researchViews';
import { loadTaskGraphLayout } from './taskGraphLayout';
import { loadWorkbenchDrafts } from './workbenchDraftRuntime';

const root = document.getElementById('research-root');
if (root)
  void loadWorkbenchDrafts().then(async () => {
    await loadTaskGraphLayout().catch(() => undefined);
    render(createElement(ResearchApp, {}), root);
  });
