// O atendimento passo a passo: cada tela e uma pergunta com opcoes numeradas. `0` volta, e `menu` ou Ctrl+C vao
// para o comeco. Quem faz o trabalho sao os mesmos comandos do terminal.
use alloc::{format, string::String, vec, vec::Vec};

use super::{acima, casa, conta, disco, e_sim, janela, mostravel, nome_do_disco, programa, tarefas, Alvo, Faz, Terminal};
use crate::kernel::{instala, interrupcoes, limpa_tudo};
use crate::{diz, escreve};

const POR_TELA: usize = 15;
const ARQUIVOS_MAX: usize = 500;

fn titulo(t: &str) {
    limpa_tudo();
    janela::cor(janela::CIANO);
    diz!("\n  {t}\n");
    janela::cor(janela::NORMAL);
}

fn textos(t: &[&str]) -> Vec<String> { t.iter().map(|t| String::from(*t)).collect() }
fn ultimo(c: &str) -> &str { c.rsplit('/').next().unwrap_or(c) }
fn e_pasta(c: &str) -> bool { disco::acha(c).is_some_and(|a| a.pasta) }
fn aspas(c: &str) -> String { format!("\"/{c}\"") }

/// Tudo o que ha em `raiz`, em todas as pastas dela: so os arquivos, ou so as pastas
fn tudo_em(raiz: &str, pastas: bool) -> Vec<String> {
    let (mut achados, mut faltam, mut vistas) = (Vec::new(), vec![String::from(raiz)], 0);
    while let Some(p) = faltam.pop() {
        vistas += 1;
        if vistas > 2000 || achados.len() >= ARQUIVOS_MAX || interrupcoes::pediu_para_parar() { break; }
        for a in disco::lista(&p).unwrap_or_default() {
            let c = format!("{p}/{}", a.nome);
            if a.pasta == pastas { achados.push(c.clone()); }
            if a.pasta && c.split('/').count() < 16 { faltam.push(c); }
        }
    }
    achados.sort_by_key(|c| (ultimo(c).to_lowercase(), c.clone()));
    achados
}

/// O arquivo primeiro, e depois a pasta
fn com_a_pasta(c: &str) -> String { format!("{:<30} em /{}", mostravel(ultimo(c)), mostravel(acima(c))) }

impl Terminal {
    /// O comeco. Nao espera a resposta: o numero vem no `pyxel>`, que continua aceitando qualquer comando.
    pub(super) fn menu(&mut self) {
        titulo("PYXEL");
        self.mostra_menu();
    }

    pub(super) fn mostra_menu(&mut self) {
        diz!("  Oi, Bruno! O que voce quer fazer?\n");
        self.lista.clear();
        for (nome, oque) in [
            ("Meus arquivos", "ver, escrever e organizar"),
            ("Programas", "comecar, trocar e fechar"),
            ("Falar com o Claude", "perguntar qualquer coisa"),
            ("Internet", "testar, e baixar arquivos"),
            ("Este computador", "pecas, discos, memoria e hora"),
            ("Testes e ajuda", "todos os comandos, e os testes do kernel"),
            ("Desligar ou reiniciar", ""),
        ] { self.mostra_item(Alvo::Aberto(0), format_args!("{nome:<24}{oque}")); }
        diz!("\n  Digite o numero e aperte Enter.\n");
        self.no_menu = true;
    }

    /// O numero escolhido no comeco
    pub(super) fn setor(&mut self, n: usize) {
        (self.guiado, self.sai) = (true, false);
        match n {
            1 => self.meus_arquivos(),
            2 => self.meus_programas(),
            3 => self.fala_com_claude(),
            4 => self.minha_internet(),
            5 => self.computador(),
            6 => self.testes(),
            7 => self.desligar(),
            _ => {}
        }
        self.guiado = false;
        self.sugestao.clear();
        self.menu();
    }

    /// Mostra as opcoes e espera uma. `None` e voltar.
    fn escolhe(&mut self, nome: &str, nota: &str, opcoes: &[String]) -> Option<usize> {
        let mut comeco = 0;
        let mut erro = false;
        while !self.sai {
            titulo(nome);
            if !nota.is_empty() { diz!("  {nota}\n"); }
            self.lista.clear();
            let aqui = &opcoes[comeco..opcoes.len().min(comeco + POR_TELA)];
            for o in aqui { self.mostra_item(Alvo::Aberto(0), format_args!("{o}")); }
            let tem_mais = comeco + aqui.len() < opcoes.len();
            if tem_mais { self.mostra_item(Alvo::Aberto(0), format_args!("Ver mais")); }
            janela::marca((self.vez as u32) << 16);
            escreve!("    0  Voltar");
            janela::marca(0);
            diz!("\n");
            if erro { super::aviso(format_args!("Nao entendi. Digite um dos numeros de cima, ou 0 para voltar.")); }
            self.opcoes = true;
            self.sugestao.clear();
            let dito = self.pergunta_algo("  Digite o numero> ");
            self.opcoes = false;
            self.lista.clear();
            let dito = dito.trim();
            if self.sai { break; }
            if ["menu", "inicio"].iter().any(|m| m.eq_ignore_ascii_case(dito)) { self.sai = true; break; }
            if ["0", "voltar", "volta", "back"].iter().any(|v| v.eq_ignore_ascii_case(dito)) { return None; }
            erro = false;
            match dito.parse::<usize>() {
                Ok(n) if (1..=aqui.len()).contains(&n) => return Some(comeco + n - 1),
                Ok(n) if tem_mais && n == aqui.len() + 1 => { comeco += POR_TELA; continue; }
                _ => {}
            }
            // Escrever a opcao tambem vale, se so uma servir
            let dito = dito.to_lowercase();
            let mut servem = opcoes.iter().enumerate().filter(|o| dito.len() >= 3 && o.1.to_lowercase().contains(&dito)).map(|o| o.0);
            if let (Some(um), None) = (servem.next(), servem.next()) { return Some(um); }
            erro = true;
        }
        None
    }

    /// Uma resposta escrita. `None` e voltar.
    fn pede(&mut self, o_que: &'static str) -> Option<String> {
        if self.sai { return None; }
        self.sugestao.clear();
        let r = self.pergunta_algo(o_que);
        let r = r.trim();
        if r.eq_ignore_ascii_case("menu") { self.sai = true; }
        if self.sai || r.is_empty() || r == "0" { None } else { Some(String::from(r)) }
    }

    /// Um nome novo, sem pasta
    fn pede_nome(&mut self, o_que: &'static str) -> Option<String> {
        loop {
            let n = self.pede(o_que)?;
            let n = n.trim_matches(['"', '\'']).trim();
            if !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', ':', '"', '*', '?', '<', '>', '|']) { return Some(String::from(n)); }
            super::aviso(format_args!("Esse nome nao serve. Use letras, numeros, espaco, ponto e traco."));
        }
    }

    /// Deixa a pessoa ler antes de trocar de tela
    fn continua(&mut self) {
        if self.sai { return; }
        self.sugestao.clear();
        diz!("");
        let r = self.pergunta_algo("  Enter para continuar> ");
        if r.trim().eq_ignore_ascii_case("menu") { self.sai = true; }
    }

    // ===== Arquivos =====

    fn meus_arquivos(&mut self) {
        let opcoes = textos(&["Ver meus arquivos", "Escrever uma nota nova", "Minhas pastas", "Criar uma pasta", "Procurar pelo nome", "Pendrives e outros discos"]);
        while let Some(n) = self.escolhe("MEUS ARQUIVOS", "", &opcoes) {
            match n {
                0 => self.ver_todos("MEUS ARQUIVOS", false),
                1 => self.nota_nova(),
                2 => self.ver_todos("MINHAS PASTAS", true),
                3 => if self.arruma_casa() { if let Some(p) = self.escolhe_pasta("CRIAR UMA PASTA", "Dentro de qual?") { self.pasta_nova(&p); self.continua(); } },
                4 => self.procura(),
                _ => self.outros_discos(),
            }
        }
    }

    /// Na primeira vez, cria as quatro pastas. Devolve se ha onde guardar.
    fn arruma_casa(&mut self) -> bool {
        if e_pasta(casa::EU) { return true; }
        let Some(0) = self.escolhe("PRIMEIRA VEZ", "Preciso preparar o lugar das suas coisas neste disco. O que ja existe fica como esta.", &textos(&["Preparar agora"])) else { return false };
        titulo("PRIMEIRA VEZ");
        let certo = casa::COMODOS.iter().filter(|c| !e_pasta(c.0)).all(|c| conta(disco::cria_pasta(c.0)));
        diz!("  {}", if certo { "Pronto! O que e seu fica na pasta: eu" } else { "Nao consegui preparar." });
        self.continua();
        certo
    }

    fn ver_todos(&mut self, nome: &str, pastas: bool) {
        if !self.arruma_casa() { return; }
        while !self.sai {
            let achados = tudo_em(casa::EU, pastas);
            let nota = match (achados.is_empty(), pastas) {
                (true, false) => "Voce ainda nao tem arquivos. Volte e escolha: Escrever uma nota nova",
                (true, true) => "Voce ainda nao tem pastas. Volte e escolha: Criar uma pasta",
                (false, false) => "Qual arquivo?",
                (false, true) => "Qual pasta?",
            };
            let Some(i) = self.escolhe(nome, nota, &achados.iter().map(|c| com_a_pasta(c)).collect::<Vec<_>>()) else { return };
            if pastas { self.da_pasta(achados[i].clone()); } else { self.do_arquivo(achados[i].clone()); }
        }
    }

    fn nota_nova(&mut self) {
        if !self.arruma_casa() { return; }
        titulo("NOTA NOVA");
        diz!("  Que nome vai ter? Por exemplo: compras. 0 volta.");
        let Some(mut nome) = self.pede_nome("  Nome> ") else { return };
        if !nome.contains('.') { nome += ".txt"; }
        let Some(p) = self.escolhe_pasta("NOTA NOVA", &format!("Em qual pasta guardo {}?", mostravel(&nome))) else { return };
        let c = format!("{p}/{nome}");
        titulo(&format!("NOTA NOVA: {}", mostravel(&nome)));
        if disco::acha(&c).is_some() { diz!("  Ja existe algo com esse nome ai. O que voce escrever vai para o fim.\n"); }
        self.escreve(&aspas(&c));
        self.continua();
    }

    /// Escolhe uma das pastas da pessoa, ou cria uma
    fn escolhe_pasta(&mut self, nome: &str, nota: &str) -> Option<String> {
        let mut pastas = vec![String::from(casa::EU)];
        pastas.extend(tudo_em(casa::EU, true));
        if e_pasta("pendrive") { pastas.push(String::from("pendrive")); }
        let mut opcoes: Vec<String> = pastas.iter().map(|c| match c.as_str() {
            casa::EU => String::from("Minhas coisas"),
            "pendrive" => String::from("No pendrive"),
            c => com_a_pasta(c),
        }).collect();
        opcoes.push(String::from("Criar uma pasta nova"));
        let i = self.escolhe(nome, nota, &opcoes)?;
        if i < pastas.len() { return Some(pastas.swap_remove(i)); }
        titulo(nome);
        let nova = self.pasta_nova(casa::EU);
        if nova.is_none() { self.continua(); }
        nova
    }

    fn pasta_nova(&mut self, dentro: &str) -> Option<String> {
        diz!("  Que nome vai ter a pasta? 0 volta.");
        let c = format!("{dentro}/{}", self.pede_nome("  Nome> ")?);
        if disco::acha(&c).is_some() { super::aviso(format_args!("Ja existe algo com esse nome.")); return None; }
        if !conta(disco::cria_pasta(&c)) { return None; }
        diz!("  Pasta criada em /{}", mostravel(&c));
        Some(c)
    }

    fn procura(&mut self) {
        titulo("PROCURAR");
        diz!("  Escreva uma parte do nome. 0 volta.");
        let Some(parte) = self.pede("  Procurar> ") else { return };
        let parte = parte.to_lowercase();
        while !self.sai {
            let achados: Vec<String> = tudo_em("", false).into_iter().map(|c| String::from(c.trim_start_matches('/'))).filter(|c| ultimo(c).to_lowercase().contains(&parte)).collect();
            let nota = if achados.is_empty() { "Nao achei nada com esse nome." } else { "Achei estes. Qual?" };
            let Some(i) = self.escolhe("PROCURAR", nota, &achados.iter().map(|c| com_a_pasta(c)).collect::<Vec<_>>()) else { return };
            self.do_arquivo(achados[i].clone());
        }
    }

    fn outros_discos(&mut self) {
        while !self.sai {
            let (mut opcoes, mut onde) = (Vec::new(), Vec::new());
            for d in disco::mostra() {
                for (n, tipo) in &d.partes {
                    let Some(n) = n else { continue };
                    opcoes.push(format!("{} de {} MB, {tipo}{}", super::maiuscula(&nome_do_disco(d.tipo)), d.mb, if d.grava { "" } else { " (so para ler)" }));
                    onde.push(format!("{n}:"));
                }
            }
            let nota = if onde.is_empty() { "Nenhum disco que eu saiba ler." } else { "Qual disco?" };
            let Some(i) = self.escolhe("DISCOS", nota, &opcoes) else { return };
            self.dentro(onde.swap_remove(i));
        }
    }

    /// O que ha dentro de uma pasta: os arquivos primeiro
    fn dentro(&mut self, pasta: String) {
        while !self.sai {
            let Some(mut itens) = disco::lista(&pasta) else {
                super::aviso(format_args!("Nao consegui ler essa pasta."));
                return self.continua();
            };
            itens.sort_by_key(|a| (a.pasta, a.nome.to_lowercase()));
            let opcoes: Vec<String> = itens.iter().map(|a| if a.pasta { format!("{:<30} pasta", mostravel(&a.nome)) } else { format!("{:<30} {} bytes", mostravel(&a.nome), a.tam) }).collect();
            let nota = if itens.is_empty() { "Pasta vazia." } else { "Qual?" };
            let Some(i) = self.escolhe(&format!("DENTRO DE /{}", mostravel(&pasta)), nota, &opcoes) else { return };
            let c = format!("{pasta}/{}", itens[i].nome);
            if itens[i].pasta { self.da_pasta(c); } else { self.do_arquivo(c); }
        }
    }

    fn do_arquivo(&mut self, mut c: String) {
        let opcoes = textos(&["Abrir", "Escrever mais no fim", "Copiar", "Mudar de pasta", "Mudar o nome", "Apagar", "Detalhes"]);
        while disco::acha(&c).is_some() {
            let Some(n) = self.escolhe(&mostravel(ultimo(&c)), &format!("Esta em /{}. O que eu faco com ele?", mostravel(acima(&c))), &opcoes) else { return };
            titulo(&mostravel(ultimo(&c)));
            match n {
                0 => self.abre_alvo(Alvo::Caminho(c.clone())),
                1 => self.escreve(&aspas(&c)),
                n => if !self.mexe(&mut c, n - 2) { continue; },
            }
            self.continua();
        }
    }

    fn da_pasta(&mut self, mut c: String) {
        let opcoes = textos(&["Ver o que ha dentro", "Criar uma pasta aqui dentro", "Copiar", "Mudar de pasta", "Mudar o nome", "Apagar com tudo dentro", "Detalhes"]);
        while disco::acha(&c).is_some() {
            let Some(n) = self.escolhe(&format!("PASTA {}", mostravel(ultimo(&c))), "O que eu faco com ela?", &opcoes) else { return };
            titulo(&format!("PASTA {}", mostravel(ultimo(&c))));
            match n {
                0 => { self.dentro(c.clone()); continue; }
                1 => { self.pasta_nova(&c); }
                n => if !self.mexe(&mut c, n - 2) { continue; },
            }
            self.continua();
        }
    }

    /// O que serve para arquivos e pastas. Devolve se ha algo na tela para ler.
    fn mexe(&mut self, c: &mut String, o_que: usize) -> bool {
        match o_que {
            0 | 1 => {
                let nome = String::from(ultimo(c));
                let Some(p) = self.escolhe_pasta(if o_que == 0 { "COPIAR" } else { "MUDAR DE PASTA" }, &format!("Para onde vai {}?", mostravel(&nome))) else { return false };
                let para = format!("{p}/{nome}");
                titulo(&mostravel(&nome));
                if disco::acha(&para).is_some() { super::aviso(format_args!("Ja existe algo com esse nome nessa pasta.")); return true; }
                self.leva(&format!("{} to {}", aspas(c), aspas(&para)), o_que == 1);
                if o_que == 1 && disco::acha(c).is_none() { *c = para; }
            }
            2 => {
                diz!("  Qual e o nome novo? 0 volta.");
                let Some(mut nome) = self.pede_nome("  Nome> ") else { return false };
                // Sem o final, o arquivo continua do mesmo tipo
                if !nome.contains('.') && !e_pasta(c) { if let Some((_, fim)) = ultimo(c).rsplit_once('.') { nome = format!("{nome}.{fim}"); } }
                let para = match acima(c) { "" => nome, p => format!("{p}/{nome}") };
                // So as letras maiusculas podem mudar no mesmo nome
                if disco::acha(&para).is_some() && !para.eq_ignore_ascii_case(c) { super::aviso(format_args!("Ja existe algo com esse nome.")); return true; }
                self.leva(&format!("{} to {}", aspas(c), aspas(&para)), true);
                if disco::acha(&para).is_some() { *c = para; }
            }
            3 => self.apaga(&aspas(c)),
            _ => self.detalhes(&aspas(c)),
        }
        true
    }

    // ===== Programas =====

    fn meus_programas(&mut self) {
        while !self.sai {
            let abertos = tarefas::abertas().count();
            let Some(n) = self.escolhe("PROGRAMAS", "", &[String::from("Comecar um programa"), format!("Ver os abertos ({abertos})"), String::from("Fechar todos")]) else { return };
            match n {
                0 => self.comeca_um(),
                1 => self.os_abertos(),
                _ => { titulo("PROGRAMAS"); self.fecha("tudo"); diz!("  Pronto."); self.continua(); }
            }
        }
    }

    fn comeca_um(&mut self) {
        while !self.sai {
            let mut todos = super::programas_que_ha();
            let opcoes: Vec<String> = todos.iter().map(|(nome, de)| format!("{:<20} {}", mostravel(nome), match (nome.as_str(), *de) {
                ("ola", "") => "diz oi",
                ("adivinha", "") => "jogo de adivinhar o numero",
                ("conta", "") => "conta os segundos",
                (_, de) => de,
            })).collect();
            let Some(i) = self.escolhe("COMECAR UM PROGRAMA", "Qual?", &opcoes) else { return };
            let nome = todos.swap_remove(i).0;
            let jeitos = textos(&["Comecar", "Comecar e escrever algo para ele", "Deixar rodando atras"]);
            let Some(jeito) = self.escolhe(&mostravel(&nome), "Ctrl+C fecha o programa. Ctrl+Z deixa ele rodando atras.", &jeitos) else { continue };
            titulo(&mostravel(&nome));
            let texto = if jeito == 1 { match self.pede("  O que eu digo a ele?> ") { Some(t) => t, None => continue } } else { String::new() };
            let Some(p) = programa::acha(&nome) else { super::aviso(format_args!("Nao consegui ler esse programa.")); self.continua(); continue };
            programa::roda(&mostravel(&nome), p, &texto, jeito == 2);
            self.continua();
        }
    }

    fn os_abertos(&mut self) {
        while !self.sai {
            let abertos: Vec<(usize, String)> = tarefas::abertas().map(|(i, nome, quadros, faz)| (i, format!("{nome:<20} {:>7} KB  {faz}", quadros * 4))).collect();
            let nota = if abertos.is_empty() { "Nenhum programa aberto." } else { "Qual?" };
            let Some(n) = self.escolhe("PROGRAMAS ABERTOS", nota, &abertos.iter().map(|a| a.1.clone()).collect::<Vec<_>>()) else { return };
            let i = abertos[n].0;
            let Some(faz) = self.escolhe("PROGRAMA ABERTO", &abertos[n].1, &textos(&["Trazer para a frente", "Fechar"])) else { continue };
            titulo("PROGRAMA ABERTO");
            if faz == 0 { self.abre_alvo(Alvo::Aberto(i)); } else if tarefas::aberto(i) { tarefas::fecha(i, tarefas::Fim::Parado); }
            self.continua();
        }
    }

    // ===== Claude e internet =====

    fn fala_com_claude(&mut self) {
        while !self.sai {
            let tem = instala::instalado();
            // A ponte so existe quando o Pyxel abre pelo Windows, com o Ponte.exe
            let ponte = crate::claude::tem_ponte(&crate::Sistema::Kernel);
            let mut opcoes = if ponte { textos(&["Fazer uma pergunta"]) } else { Vec::new() };
            opcoes.extend(textos(if tem { &["Abrir o Claude Code", "Atualizar o Claude Code"][..] } else { &["Instalar o Claude Code"] }));
            let nota = "O Claude Code faz trabalhos no computador. Ele pede o login da sua conta.";
            let Some(n) = self.escolhe("FALAR COM O CLAUDE", nota, &opcoes) else { return };
            titulo(&opcoes[n].to_uppercase());
            match n + !ponte as usize {
                0 => {
                    diz!("  Escreva a pergunta e aperte Enter. 0 volta.\n");
                    while let Some(p) = self.pede("  Voce> ") { self.pela_ponte(&p); }
                    continue;
                }
                1 if tem => self.faz(Faz::Comeca, instala::NOME, "start"),
                _ => {
                    diz!("  Ele baixa uns 160 MB da internet, e ocupa uns 330 MB.\n");
                    self.faz(Faz::Instala, "claude", "install");
                }
            }
            self.continua();
        }
    }

    fn minha_internet(&mut self) {
        while let Some(n) = self.escolhe("INTERNET", "", &textos(&["Testar a internet", "Baixar um arquivo"])) {
            if n == 0 {
                titulo("TESTAR A INTERNET");
                self.faz(Faz::Rede, "", "rede");
            } else {
                if !self.arruma_casa() { continue; }
                titulo("BAIXAR UM ARQUIVO");
                diz!("  Escreva o endereco. Por exemplo: site.com/arquivo.txt. 0 volta.");
                let Some(e) = self.pede("  Endereco> ") else { continue };
                let e = if e.contains("://") { e } else { format!("https://{e}") };
                let Some(p) = self.escolhe_pasta("BAIXAR UM ARQUIVO", "Em qual pasta guardo?") else { continue };
                titulo("BAIXAR UM ARQUIVO");
                self.baixa(&format!("{e} to {}", aspas(&p)));
            }
            self.continua();
        }
    }

    // ===== O computador =====

    fn computador(&mut self) {
        let opcoes = textos(&["As pecas dele", "Os discos", "Memoria livre", "Dia e hora", "Ha quanto tempo esta ligado", "Drivers", "Sobre o Pyxel OS"]);
        while let Some(n) = self.escolhe("ESTE COMPUTADOR", "", &opcoes) {
            titulo(&opcoes[n].to_uppercase());
            let faz = [Faz::Placas, Faz::Discos, Faz::Memoria, Faz::Data, Faz::Tempo, Faz::Drivers, Faz::Sobre][n];
            self.faz(faz, "", "");
            self.continua();
        }
    }

    fn testes(&mut self) {
        while let Some(n) = self.escolhe("TESTES E AJUDA", "", &textos(&["Todos os comandos, para digitar direto", "Testar a memoria", "Testar o relogio", "Causar um erro de proposito"])) {
            let (nome, teste) = match n {
                0 => { titulo("COMANDOS"); self.ajuda(""); self.continua(); continue; }
                1 => ("TESTAR A MEMORIA", "memoria"),
                2 => ("TESTAR O RELOGIO", "tempo"),
                _ => {
                    let erros = ["pagina", "nulo", "escrita", "executa", "pilha", "panico"];
                    let Some(i) = self.escolhe("CAUSAR UM ERRO", "Serve para ver a tela de erro. O computador PARA, e so volta reiniciando.", &textos(&erros)) else { continue };
                    ("CAUSAR UM ERRO", erros[i])
                }
            };
            titulo(nome);
            self.faz(Faz::Prova, teste, "");
            self.continua();
        }
    }

    fn desligar(&mut self) {
        let Some(n) = self.escolhe("DESLIGAR OU REINICIAR", "", &textos(&["Desligar", "Reiniciar"])) else { return };
        if tarefas::abertas().next().is_some() {
            diz!("  Ha programas abertos, e eles vao fechar.");
            if !e_sim(&self.pergunta_algo("  sim ou nao? ")) { return; }
        }
        self.faz(if n == 0 { Faz::Desliga } else { Faz::Reinicia }, "", "");
        self.continua();
    }
}
