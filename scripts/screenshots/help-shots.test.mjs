// help-shots.mjs: the names a Help popover's shot gets never hold a counter or a count.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { slug, template, variants } from './help-shots.mjs'

test("a key drops 'About' and any count a heading shows", () => {
  assert.equal(slug('About who can approve'), 'who-can-approve')
  assert.equal(slug('Within tolerance 1'), 'within-tolerance')
  assert.equal(slug("Why can't I add it?"), 'why-can-t-i-add-it')
})

test('one label with several texts is named by the words only each has', () => {
  const texts = ['You have read access, so you can only view it.', 'You have write access, so you can only view it.']
  assert.deepEqual(variants(texts), ['read', 'write'])
  const long = (access) => `Only an admin or maintainer of the repository can add it. You have ${access} access.`
  assert.deepEqual(variants([long('write'), long('read')]), ['write', 'read'], 'past the first 48 characters')
})

test('texts no word tells apart are refused rather than numbered', () => {
  assert.throws(() => variants(['Same words here', 'here Same words']), /no name can say/)
})

test('a popover showing different data is one popover', () => {
  const on = (branch) => `Approved snapshots become the baseline for later builds on ${branch}.`
  assert.equal(template(on('checkout-redesign')), template(on('cli-help')))
  assert.equal(template('Approving here covers all 2.'), template('Approving here covers all 4.'))
  assert.notEqual(template('You have read access.'), template('You have write access.'))
})
