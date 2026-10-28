// The Tauri CLI, run after making sure Rust is there (Tauri builds the app's native part with it): on a fresh clone
// "npm run windows:build" installs Rust first. Usage: npm run tauri -- <tauri arguments>.
import cli from '@tauri-apps/cli';
import { loadEnv } from './dotenv.mjs';
import { ensure } from './setup.mjs';

// JAVA_HOME, ANDROID_HOME, NDK_HOME for Android builds, FOLIO_CALIBRE_DIR and FOLIO_KINDLE_PREVIEWER for the app
// started by "tauri dev": from .env (npm run env) unless the environment has them.
loadEnv();
const args = process.argv.slice(2);
// Help and version need nothing installed.
const informational = !args.length || args.some((a) => ['-h', '--help', '-V', '--version', 'help'].includes(a));
if (!informational && !(await ensure({ android: args[0] === 'android', quiet: true }))) {
  console.error('\nRun "npm run setup" to install what is missing.');
  process.exit(1);
}
try {
  await cli.run(args, 'npm run tauri');
} catch (error) {
  console.error(error instanceof Error ? error.message : error);
  process.exit(1);
}
