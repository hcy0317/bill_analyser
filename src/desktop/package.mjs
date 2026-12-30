import { packager } from '@electron/packager';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
const root=path.dirname(fileURLToPath(import.meta.url));
const output=await packager({dir:root,out:process.env.BILL_DESKTOP_PACKAGE_OUTPUT?path.resolve(process.env.BILL_DESKTOP_PACKAGE_OUTPUT):path.join(root,'../../.runtime/electron'),name:'Bill Analyser Dev',platform:'win32',arch:'x64',asar:true,overwrite:false,prune:true,ignore:[/^\/test(?:\/|$)/,/^\/package\.mjs$/]});
console.log(output.join('\n'));
