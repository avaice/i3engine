for (const label of ["x", "東京🎷"]) {
    for (const text of ["-0.0", "1793102450123", "1.25", "12345678901234567890123456789012", "123456789012345678901234567890123", "1e309", "5e-324", "1e-", "1.", "-.0", "01"]) {
        try {
            let n = JSON.parse('["' + label + '",' + text + ']')[1];
            console.log(Object.is(n, -0), n === Number(text));
        } catch (e) {
            console.log(e.name);
        }
    }
}
