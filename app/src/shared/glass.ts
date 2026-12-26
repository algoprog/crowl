/** Whether what is behind the search window can show through it, dimly. Windows draws that since Windows 11, version 22H2. */
export const glass = process.platform === 'darwin' || (process.platform === 'win32' && Number(process.getSystemVersion().split('.')[2]) >= 22621)
