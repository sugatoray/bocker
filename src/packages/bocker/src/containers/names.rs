//! Names for containers that got none: an adjective and the last name of a
//! scientist or an engineer, as in Docker, but from lists of Bocker's own.

use anyhow::{Result, anyhow, bail};

const FIRST: &str = "
able agile airy amber ample balmy bold brave breezy bright brisk bubbly busy calm candid careful
cheerful chilly clever cosmic cozy crisp curious dapper daring dazzling deft dreamy eager earnest
easy elegant epic fair fancy fearless festive fluent focused fond frosty gallant gentle gifted
glad golden graceful grand happy hardy hearty honest hopeful humble inspiring jolly jovial keen
kind lively loyal lucid lucky mellow merry mighty mild modest musing neat nimble noble patient
peaceful placid playful polite proud quick quiet quirky radiant ready relaxed rosy serene sharp
shiny silent silver smart snappy snug sleepy steady sturdy sunny swift tender thrifty tidy tranquil
trusty upbeat valiant vibrant vigilant vivid warm wise witty wistful zany zealous zen zesty";

const LAST: &str = "
abel agnesi aiken alvarez ampere archimedes aryabhata avicenna babbage bacon banach banneker bardeen
bartik becquerel bell berners bernoulli bessel bhabha bhaskara blackwell bohr boltzmann boole born
bose boyle brahe brahmagupta brattain buck cannon cantor carnot carson carver cauchy cavendish
celsius cerf chandrasekhar chatelet chebyshev clarke copernicus coulomb curie dalton
darwin davinci dedekind dijkstra dirac doppler easley edison ehrlich einstein elion engelbart
euclid euler faraday fermat fermi feynman fibonacci fleming fourier franklin galileo galois gauss
germain goddard godel goodall hamilton hamming hawking heisenberg herschel hertz hilbert hippocrates
hodgkin hopper hubble huygens hypatia jackson jang jemison jennings johnson joule kalam kepler
khayyam khorana kirch knuth kovalevsky lagrange lamarr laplace leakey leavitt leibniz linnaeus
lovelace lumiere maxwell mayer mccarthy mcclintock meitner mendel mendeleev milner mirzakhani morse
napier nash neumann newton nightingale nobel noether noyce ohm oppenheimer pascal pasteur pauli
payne perlman planck poincare poisson ptolemy raman ramanujan ride riemann ritchie roentgen rubin
rutherford saha sammet sanger schrodinger shannon shirley sinoussi snyder somerville stokes tereshkova
tesla tharp thompson torvalds turing villani volta wallace watt wescoff wien wiles wing wozniak
wright wu yalow yonath zhukovsky";

/// Names before a number goes after them, and then with one.
const TRIES: usize = 6;

fn pick(list: &str, number: u32) -> &str {
    let count = list.split_whitespace().count();
    list.split_whitespace()
        .nth(number as usize % count)
        .unwrap_or_default()
}

/// A name that `taken` does not know.
pub(super) fn generate(taken: impl Fn(&str) -> bool) -> Result<String> {
    for attempt in 0..TRIES * 10 {
        let mut bytes = [0u8; 12];
        getrandom::fill(&mut bytes).map_err(|e| anyhow!("generate container name: {e}"))?;
        let number = |at: usize| {
            u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let mut name = format!("{}_{}", pick(FIRST, number(0)), pick(LAST, number(4)));
        if attempt >= TRIES {
            name.push_str(&(number(8) % 1000).to_string());
        }
        if !taken(&name) {
            return Ok(name);
        }
    }
    bail!("could not find a free name for the container: use --name")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_lists_have_plain_words_once() {
        for list in [FIRST, LAST] {
            let words: Vec<_> = list.split_whitespace().collect();
            assert!(words.len() > 100);
            assert!(
                words
                    .iter()
                    .all(|word| word.bytes().all(|b| b.is_ascii_lowercase()))
            );
            let different: BTreeSet<_> = words.iter().collect();
            assert_eq!(different.len(), words.len());
        }
        assert!(FIRST.contains("dreamy") && LAST.contains("saha"));
    }

    #[test]
    fn a_number_follows_when_the_names_are_taken() {
        let plain = |name: &str| name.bytes().all(|b| !b.is_ascii_digit());
        assert!(plain(&generate(|_| false).unwrap()));
        assert!(!plain(&generate(plain).unwrap()));
        assert!(generate(|_| true).is_err());
    }
}
