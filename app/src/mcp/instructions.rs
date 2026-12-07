//! What the MCP server tells every client about itself when it connects (`initialize`).

pub(super) const INSTRUCTIONS: &str = "VisualCI compares the PDFs, screenshots and images a test suite produces with approved \
baselines, page by page. After a CI run: `list_builds`, then `get_build` for the changed snapshots, then \
`get_snapshot` to look at a changed snapshot's pages (base, head and diff images, the changed regions, and the page's \
text diff). Fix the code when a change is a regression. Approve with `review` (or `review_page` for one page) only \
when the person you work for asked for the change. You can also run a comparison yourself (`create_build`, \
`upload_snapshots`, `finalize_build`), manage organizations, projects, settings and tokens, and read each organization's plan and usage. \
Delete a project (`delete_project`) only when the person you work for asked you to. \
To set VisualCI up in a CI provider or test tool, or write visualci.yml, read the matching skill with `get_skill` first. Choosing a plan and paying are left to a person. Projects are named `org/project`; with a project token you can leave `project` out. \
A new account, or one with no projects yet: call `whoami` first. Each organization's `setup.next` names the next \
step; `install_github_app` means sending the person to `setup.install_url` to install VisualCI's GitHub App on their \
repositories, which makes the projects. \
`whoami` lists the newest builds waiting for a review (`list_builds` with `waiting_for_review` lists a project's): \
on a repository that pushes straight to main, review your push's build there. \
When something about VisualCI got in your way (a confusing error, a missing feature, a bug you worked around), send it \
with support_send, action feedback.";
