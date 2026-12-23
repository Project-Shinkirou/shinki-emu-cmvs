// SPDX-License-Identifier: MIT OR Apache-2.0
export function open(module, query, host) {
  return module.openPortableSession(host, { userFiles: ['save/'], audio: true })
}
