import type { Reader } from '../service'
import { chatgpt } from './chatgpt'
import { claude } from './claude'
import { notionWindow } from './notion-window'
import { outlookHome, outlookWork } from './outlook'
import { perplexity } from './perplexity'
import { reddit } from './reddit'
import { slack } from './slack'
import { teamsHome, teamsWork } from './teams'

/** Services signed in to on their own page, in a window of Crowler. In the order they are shown. */
export const windows: Reader[] = [slack, teamsWork, teamsHome, outlookWork, outlookHome, notionWindow, chatgpt, claude, perplexity, reddit]
