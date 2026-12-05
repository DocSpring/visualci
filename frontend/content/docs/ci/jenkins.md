---
title: Jenkins
description: Send VisualCI builds from a Jenkins pipeline. The CLI reads the commit, branch and pull request from the Git plugin and multibranch pipelines.
skill: visualci-jenkins
skill_description: Sets up VisualCI in a Jenkins pipeline (Jenkinsfile): the token as a credential, installing the CLI, creating the build, uploading snapshots and finalizing, including parallel stages. Use when the user wants visual or snapshot review in Jenkins, or a project has a Jenkinsfile and VisualCI. Not for other CI providers, or for writing the tests themselves.
---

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
          curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/v{{cli_version}}/visualci-x86_64-unknown-linux-musl.tar.gz
          echo "{{cli_sha256}}  visualci.tar.gz" | sha256sum -c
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

See [Other CI providers](/docs/ci/other/) for the environment variables and how shards work.
