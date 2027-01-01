import { D, I, W } from '../mock/data.ts';

/**
 * How to get to each dialog of the app in which something can be typed or chosen. tests/browser/agreed.ts opens every one of them, enters something
 * and tries every way out. tests/unit/asks.test.ts fails when a dialog in the source is in neither list.
 */
export interface Way { as: 'aisyah' | 'badrul' | 'admin'; at: string; /** Something that has to be so first; see BEFORE in agreed.ts. */ before?: string; /** A selector to click, or a selector and what to put there. */ steps: (string | [string, string])[] }
const b = (name: string) => 'role=button[name="' + name + '"]', like = (name: string) => 'role=button[name=/^' + name + '/]', row = (name: string) => '.settings-list > div:has(dt:text-is("' + name + '")) button', send = 'dialog[open] button[type=submit]';
const item = '/items/' + I.interview, details = item + '?tab=details', key: Way['steps'] = [b('Make a key'), ['dialog input', 'Production'], send];
export const WAYS: Record<string, Way[]> = {
  'pages/item/pictures.tsx | Correct': [{ as: 'aisyah', at: '/items/' + I.doc + '?tab=pictures', steps: [b('Correct')] }],
  'pages/account.tsx | Use an authenticator app': [{ as: 'aisyah', at: '/account', steps: [b('Use an authenticator app')] }],
  'pages/account.tsx | Confirm with your old method': [{ as: 'aisyah', at: '/account', steps: [b('Use an authenticator app'), ['dialog input[name=code]', '654321'], send] }],
  'pages/account.tsx | Change password': [{ as: 'aisyah', at: '/account', steps: [b('Change password')] }],
  'pages/departments.tsx | Add a department': [{ as: 'admin', at: '/departments', steps: [b('Add a department')] }],
  'pages/emergency.tsx | Open emergency access': [{ as: 'admin', at: '/emergency', steps: [['main select', D.enforcement], ['main textarea', 'The case officer is in hospital and the court needs it.'], b('Open emergency access')] }],
  'pages/glossary.tsx | Add a term': [{ as: 'aisyah', at: '/glossary', steps: [b('Add a term')] }],
  'pages/integrations.tsx | Connect a system': [{ as: 'aisyah', at: '/integrations', steps: [b('Connect a system')] }],
  'pages/integrations.tsx | Make a key for': [{ as: 'aisyah', at: '/integrations', before: 'system', steps: [b('Make a key')] }],
  'pages/integrations.tsx | Make a key': [{ as: 'aisyah', at: '/integrations', before: 'system', steps: key }],
  'pages/integrations.tsx | Give access to': [{ as: 'aisyah', at: '/integrations', before: 'system', steps: [b('Give access')] }],
  'pages/item/details.tsx | Lift the legal hold': [{ as: 'aisyah', at: details, steps: [b('Place hold')] }],
  'pages/item/details.tsx | Reopen for changes': [{ as: 'aisyah', at: '/items/' + I.certified + '?tab=details', steps: [b('Reopen')] }],
  'pages/item/details.tsx | Title and classification': [{ as: 'aisyah', at: details, steps: [row('Title')] }],
  'pages/item/details.tsx | Who can open this item': [{ as: 'aisyah', at: details, steps: [row('Who can open it')] }],
  'pages/item/details.tsx | Keep until': [{ as: 'aisyah', at: details, steps: [row('Keep until')] }],
  'pages/item/details.tsx | Process again': [{ as: 'aisyah', at: details, steps: [b('Process again')] }],
  'pages/item/details.tsx | Dispose of this item': [{ as: 'aisyah', at: '/items/' + I.scan + '?tab=details', steps: [b('Dispose')] }, { as: 'aisyah', at: '/items/' + I.scan + '?tab=details', steps: [b('Dispose'), ['dialog textarea', 'No longer needed for the case.'], send] }],
  'pages/item/item.tsx | Certify this text': [{ as: 'aisyah', at: item, steps: [b('Certify')] }],
  'pages/item/speakers.tsx | Who is speaking?': [{ as: 'aisyah', at: item, steps: [like('(Name the speakers|Change names)')] }],
  'pages/item/warnings.tsx | Acknowledge this warning': [{ as: 'aisyah', at: '/items/' + I.damaged, steps: [b('Acknowledge')] }],
  'pages/monitoring.tsx | The audit log failed its check': [{ as: 'aisyah', at: '/monitoring', steps: [b('I am dealing with it')] }],
  'pages/people.tsx | Invite someone': [{ as: 'admin', at: '/people', steps: [b('Invite someone')] }],
  'pages/settings.tsx | Save text AI settings': [{ as: 'admin', at: '/settings', steps: [b('Save text AI settings')] }],
  'pages/settings.tsx | Save the new key': [{ as: 'admin', at: '/settings', steps: [['main form input[type=password]', 'AIza-not-a-real-key'], b('Save AI settings')] }],
  'pages/settings.tsx | Approve the email settings': [{ as: 'admin', at: '/settings', before: 'mail', steps: ['[data-testid=mail-unconfirmed] button'] }],
  'pages/settings.tsx | Email settings': [{ as: 'admin', at: '/settings', steps: [b('Change')] }],
  'pages/settings.tsx | Save email settings': [{ as: 'admin', at: '/settings', steps: [b('Change'), send] }],
  'pages/statement.tsx | Send back for changes': [{ as: 'badrul', at: 'in_review', steps: [b('Send back for changes')] }],
  'pages/statement.tsx | Where in the recording was this said?': [{ as: 'badrul', at: 'in_review', steps: [like('(Change link|Link to the recording)')] }],
  'pages/templates.tsx | Change the form': [{ as: 'aisyah', at: '/templates', steps: [b('New form')] }],
  'pages/workspace.tsx | Change this case or project': [{ as: 'aisyah', at: '/workspaces/' + W.case, steps: [b('Change')] }],
  'pages/workspaces.tsx | New case or project': [{ as: 'aisyah', at: '/workspaces', steps: [b('New case or project')] }],
  'ui/noadmin.tsx | Object to this': [{ as: 'aisyah', at: '/', before: 'proposal', steps: [b('Object')] }],
  'ui/sendback.tsx | Send back for changes': [{ as: 'badrul', at: 'read_back', steps: [b('Send back for changes')] }],
  'ui/sendback.tsx | did not sign': [{ as: 'badrul', at: 'given back', steps: [] }],
  'ui/speaker.tsx | Who said part': [{ as: 'badrul', at: 'unknown speaker', steps: [b('Confirm who said it')] }],
  'ui/trace.tsx | Lock the statement': [{ as: 'aisyah', at: 'to lock', steps: [b('Lock the statement')] }],
};
const ASKS = 'one question with an answer', READS = 'only shows something';
/** Nothing is typed or chosen in these. */
export const NOTHING_TO_LOSE: Record<string, string> = {
  'pages/item/pictures.tsx | -': READS,
  'pages/item/pictures.tsx | Start a new set of reviews?': ASKS,
  'pages/glossary.tsx | Remove this term': ASKS, 'pages/integrations.tsx | Unblock': ASKS, 'pages/integrations.tsx | Cancel this key': ASKS, 'pages/integrations.tsx | Remove access to': ASKS, 'pages/integrations.tsx | Remove this notice': ASKS, 'pages/integrations.tsx | Deliveries': READS,
  'pages/item/playerbar.tsx | Keyboard shortcuts': 'at once: its one switch works as soon as it is pressed', 'pages/people.tsx | Let this group in': ASKS, 'pages/people.tsx | -': ASKS, 'pages/people.tsx | Invitation sent': READS, 'pages/reports.tsx | Stop this schedule': ASKS, 'pages/statement.tsx | Add a further statement': ASKS,
  'ui/changes.tsx | -': READS, 'ui/code.tsx | -': 'the parts of StepUp itself, which every use of it goes through', 'ui/device.tsx | Delete this recording': ASKS, 'ui/export.tsx | Stop this work?': ASKS, 'ui/grants.tsx | Confirm the access of': ASKS, 'ui/grants.tsx | Take back the offer': ASKS, 'ui/kit.tsx | Drop your changes?': ASKS,
  'ui/kit.tsx | -': 'the parts of Confirm itself, which every use of it goes through', 'ui/leave.tsx | What you typed is not saved': ASKS, 'ui/leave.tsx | You are still signed in': ASKS, 'ui/noadmin.tsx | Approve the new admin': ASKS, 'ui/restore.tsx | Restore access for': ASKS, 'ui/secret.tsx | -': READS,
};
