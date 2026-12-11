describe('a page with a masked clock', () => {
  it('queues a steady screenshot', () => {
    cy.visit('page.html')
    cy.visualciScreenshot('signup/form', { mask: ['.clock'], threshold: 0.1 })
  })
})
