import type { Service } from '@shared/types'

/** Mail is read by the engine itself, the way mail programs do (IMAP), and calendars by their address. */
interface Preset extends Service { home: string; server?: string }
const address = (hint: string) => ({ id: 'address' as const, label: 'Address', hint })
const password = { id: 'secret' as const, label: 'App password', hidden: true }

export const mail: Preset[] = [
  {
    id: 'gmail', name: 'Gmail', about: 'All your mail, with labels', home: 'https://mail.google.com', colour: '#d93025', server: 'imap.gmail.com', fields: [address('you@gmail.com'), password],
    steps: ['Google lets other programs in with an app password. It needs 2-Step Verification, which most accounts have.', 'Open the page below, name it Crowler, and press Create.', 'Copy the 16 letters and paste them here.'], link: 'https://myaccount.google.com/apppasswords',
  },
  {
    id: 'icloud', name: 'iCloud Mail', about: 'Mail at icloud.com, me.com and mac.com', home: 'https://www.icloud.com', colour: '#3a8bfd', server: 'imap.mail.me.com', fields: [address('you@icloud.com'), password],
    steps: ['Open the page below and sign in with your Apple Account.', 'Choose App-Specific Passwords, make one, and name it Crowler.', 'Copy the password and paste it here.'], link: 'https://account.apple.com/account/manage',
  },
  {
    id: 'yahoo', name: 'Yahoo Mail', about: 'Mail at yahoo.com, ymail.com and others', home: 'https://mail.yahoo.com', colour: '#6001d2', server: 'imap.mail.yahoo.com', fields: [address('you@yahoo.com'), password],
    steps: ['Open the page below and sign in.', 'Choose “Generate app password”, and name it Crowler.', 'Copy the password and paste it here.'], link: 'https://login.yahoo.com/account/security',
  },
  {
    id: 'fastmail', name: 'Fastmail', about: 'All your mail, with folders', home: 'https://www.fastmail.com', colour: '#0067b9', server: 'imap.fastmail.com', fields: [address('you@fastmail.com'), password],
    steps: ['Open the page below and sign in.', 'Make a new app password with access to Mail (IMAP), and name it Crowler.', 'Copy the password and paste it here.'], link: 'https://app.fastmail.com/settings/security/tokens',
  },
  {
    id: 'mail', name: 'Other mail', about: 'Any server that speaks IMAP', home: '', colour: '#4a6670', fields: [address('you@example.com'), { ...password, label: 'Password' }, { id: 'server', label: 'Mail server', hint: 'imap.example.com' }],
    steps: ['Your mail provider’s help pages say the name of its IMAP server.', 'If it offers app passwords, make one for Crowler. Otherwise use your mail password.'],
  },
]
export const calendar: Preset = {
  id: 'calendar', name: 'Calendar by address', about: 'Google, Outlook, or any calendar with an address that ends in .ics', home: '', colour: '#2f7d5b', fields: [{ id: 'secret', label: 'Address of the calendar', hint: 'https://…/basic.ics', hidden: true }],
  steps: ['Google Calendar: open Settings, choose the calendar on the left, and copy “Secret address in iCal format”.', 'Outlook on the web: Settings, Calendar, Shared calendars, Publish a calendar, and copy the ICS link.', 'Calendars that are in your computer’s own calendar app need nothing here: switch that app on under Apps.'],
}
