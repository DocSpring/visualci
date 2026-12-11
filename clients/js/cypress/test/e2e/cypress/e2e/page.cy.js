describe('a page with a masked clock', () => {
  it('queues a steady screenshot, with the lazy image at its foot painted', () => {
    // The lazy image arrives a second late
    cy.intercept('**/red.png', (req) => req.on('response', (res) => res.setDelay(1000)))
    cy.visit('page.html')
    cy.visualciScreenshot('signup/form', { mask: ['.clock'], threshold: 0.1 })
    // The shot Cypress saved, decoded here in the browser: the lazy image's red band is near its foot
    cy.readFile('cypress/screenshots/page.cy.js/signup/form.png', 'base64').then(async (b64) => {
      const bitmap = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob())
      const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d')
      context.drawImage(bitmap, 0, 0)
      const column = context.getImageData(100, 0, 1, bitmap.height).data
      let red = false
      for (let i = 0; i < column.length; i += 4) red ||= column[i] === 255 && column[i + 1] === 0 && column[i + 2] === 0
      expect(red, 'the lazy image is painted').to.equal(true)
    })
  })
})
