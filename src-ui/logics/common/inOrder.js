let last = Promise.resolve();

/** 前のものが終わってから始める。invoke の中身は並行する fetch で、続けて呼ぶと、後のものが先に着くことがある。
    1 件が返らないと、後はすべて止まる。終わりを待つ要求をここに通さない */
export const inOrder = (send) => {
    const sent = last.then(send);
    last = sent.catch(() => {}); // 失敗しても、次は送る
    return sent;
};
