---
name: visualci-jenkins
description: "Sets up VisualCI in a Jenkins pipeline (Jenkinsfile): the token as a credential, installing the CLI, creating the build, uploading snapshots and finalizing, including parallel stages. Use when the user wants visual or snapshot review in Jenkins, or a project has a Jenkinsfile and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/jenkins.md
---

<!-- Generated from frontend/content/docs/ci/jenkins.md by frontend/scripts/skills.mjs. Edit the page. -->

# Jenkins

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

Store a project token as a **Secret text** credential, say `visualci-token`. The CLI reads the commit from `GIT_COMMIT`, the branch from `CHANGE_BRANCH`, `BRANCH_NAME` or `GIT_BRANCH`, and the pull request from `CHANGE_ID`.

```groovy
pipeline {
  agent any
  environment {
    VISUALCI_TOKEN = credentials('visualci-token')
  }
  stages {
    stage('Test') {
      steps {
        sh '''
          curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
          echo "<sha256>  visualci.tar.gz" | sha256sum -c
          mkdir -p "$WORKSPACE/bin" && tar xzf visualci.tar.gz --strip-components=1 -C "$WORKSPACE/bin" visualci-x86_64-unknown-linux-musl/visualci
        '''
        sh '''
          export PATH="$WORKSPACE/bin:$PATH"
          export VISUALCI_BUILD_ID=$(visualci build create)
          npm test -- -u   # write snapshots instead of failing; see the snapshot guides
          visualci upload --from auto src tests
          visualci build finalize
        '''
      }
    }
  }
}
```

Each `sh` step is its own shell, so keep the build's commands in one step, or pass `VISUALCI_BUILD_ID` on with `withEnv`.

## Parallel stages

Create the build once, then give each parallel stage a shard number:

```groovy
stage('Start VisualCI') {
  steps {
    script {
      env.VISUALCI_BUILD_ID = sh(script: 'bin/visualci build create --shards 2', returnStdout: true).trim()
    }
  }
}
stage('Tests') {
  parallel {
    stage('Unit') { steps { sh 'npm run test:unit -- -u && bin/visualci upload --from auto src && bin/visualci build finalize --shard 0' } }
    stage('Browser') { steps { sh 'npm run test:e2e && bin/visualci upload screenshots && bin/visualci build finalize --shard 1' } }
  }
}
```

See [Other CI providers](https://visualci.com/docs/ci/other.md) for the environment variables and how shards work.

This skill is the page https://visualci.com/docs/ci/jenkins.md. All of VisualCI's documentation: https://visualci.com/llms.txt
