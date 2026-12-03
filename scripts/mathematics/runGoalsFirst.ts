#!/usr/bin/env bun
import { retiredResearchComponent } from '../../src/solver/researchRetirement';

process.exitCode = retiredResearchComponent(process.argv.slice(2));
