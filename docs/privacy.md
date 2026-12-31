# What leaves your computer

Crowler reads and keeps everything on your computer, in [one folder](scripts.md#over-http). It reads nothing before you switch it on. It only reads: it never changes or deletes anything of yours, and sends nothing in your name. It needs no account, and nobody is told what you do with it.

This is everything that goes out.

## By itself

Neither of these says anything about you.

| What | Where |
|---|---|
| The model for search by meaning is downloaded once, about 360 MB, from [an unchanged copy](https://huggingface.co/algoprog/jina-embeddings-v5.1-omni-nano-retrieval-Q4-GGUF) | huggingface.co |
| Every few hours Crowler looks for a new version. You can switch this off in Settings, under About and updates | github.com |

## Once you set it up

| What | Where | What goes along |
|---|---|---|
| [An online account](accounts.md) | That service | The sign-in or key you gave for it |
| [A website](crawler.md) you name, and [the pages you bookmarked](readers.md#browsers) once Crowler reads that browser | That website | A visit |
| [Web search](services.md#the-web) | naget.com, or Google, Brave or DuckDuckGo if you choose one | What you look for on the web, and nothing from your things |
| Answers and labels | The language model you set | For an answer, your question and the passages that may answer it. For labels, the name of each thing and the beginning of its text. Pictures too, if the model can look at them |
| [Only what answers you](services.md#only-what-answers-you) | naget.com | Your question and passages of what was found. From mail and messages only if you switch that on as well |
| [Web pages kept here](services.md#web-pages-kept-here) | naget.com | The subject, when its pages are fetched |
| [Private collections](services.md#private-collections) | naget.com | What is in them, encrypted, so that Naget cannot read it. The program that encrypts them comes from npmjs.org, once |
| [An AI assistant](agents.md) | Whoever runs its model | What it finds with Crowler. Mail and messages are closed to it at first |
| Search by meaning on a server, set under `meaning` in `settings.json` | That server | The text of your things, what you search for, and pictures if it takes them |

If you have an account at Naget, your key for it goes along with what you ask there. A language model on your own computer, for example with Ollama, keeps its part here.
