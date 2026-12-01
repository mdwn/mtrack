// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//

/** The server answered, but not with what this page reads: a 200 is not
 *  proof of an answer (a proxy's page, `{}` or `[]` arrive as 200s too).
 *  Pages word it from i18n. */
export class BadAnswerError extends Error {
  constructor(what: string) {
    super(`The server's answer for ${what} was not understood`);
    this.name = "BadAnswerError";
  }
}
